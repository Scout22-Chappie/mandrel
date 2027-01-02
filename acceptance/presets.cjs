// Input: the textured groove plate from examples/surface/groove.json, exported as GLB.
// File compatibility and real host imports are separate results, never inferred from each other.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { PNG } = require('pngjs');
const validator = require('gltf-validator');
const root = path.resolve(__dirname, '..');
const exe = path.join(root, 'target/release/mandrel.exe');
const dir = fs.mkdtempSync(path.join(root, 'target/presets-'));
console.log(dir);
const targets = {
    blender:['Principled BSDF',1,'split',false], maya:['standardSurface',100,'split',false],
    '3ds_max':['Physical Material',100,'split',true], substance_painter:['PBR metallic roughness',1,'split',true],
    unity:['HDRP Lit',1,'mask',false], unreal_engine:['Default Lit',100,'orm',true],
    godot:['ORMMaterial3D',1,'orm',false], three_js:['MeshStandardMaterial',1,'split',false]
};
const hash = b => createHash('sha256').update(b).digest('hex');
function parse(bytes) {
    const end = 20 + bytes.readUInt32LE(12);
    const doc = JSON.parse(bytes.subarray(20,end));
    const maps = {};
    for (const image of doc.images) {
        const v = doc.bufferViews[image.bufferView];
        const start = end + 8 + (v.byteOffset || 0);
        maps[image.name] = bytes.subarray(start,start+v.byteLength);
    }
    return { doc, maps };
}
function png(bytes) {
    const img = PNG.sync.read(bytes);
    assert.deepEqual([img.width,img.height,img.depth],[2048,2048,8]);
    return img.data;
}
async function three(bytes, binding) {
    globalThis.self = globalThis;
    const { loadImage } = require('@napi-rs/canvas');
    globalThis.createImageBitmap = async blob => loadImage(Buffer.from(await blob.arrayBuffer()));
    const { GLTFLoader } = await import(pathToFileURL(require.resolve('three/addons/loaders/GLTFLoader.js')));
    const THREE = require('three');
    const { scene } = await new GLTFLoader().parseAsync(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset+bytes.length),'');
    const meshes=[];
    scene.traverse(o=>{ if(o.isMesh) meshes.push(o); });
    assert.equal(meshes.length,1);
    const { material, geometry } = meshes[0];
    assert.equal(geometry.index.count,36);
    assert.ok(geometry.attributes.uv && geometry.attributes.tangent && material.isMeshStandardMaterial);
    for(const key of ['map','normalMap','aoMap','roughnessMap','metalnessMap']) {
        assert.equal(material[key].image.width,2048,key);
        assert.equal(material[key].colorSpace,key==='map'?THREE.SRGBColorSpace:THREE.NoColorSpace);
    }
    for(const [key,slot] of Object.entries({base_color:'map',normal:'normalMap',ao:'aoMap',metallic:'metalnessMap',roughness:'roughnessMap'})) {
        const image = await loadImage(path.join(dir,binding[key].file));
        assert.equal(image.width,2048);
        const texture = new THREE.Texture(image);
        texture.flipY = false;
        texture.colorSpace = key==='base_color'?THREE.SRGBColorSpace:THREE.NoColorSpace;
        material[slot] = texture;
    }
    assert.notEqual(material.metalnessMap,material.roughnessMap);
    return {version:THREE.REVISION,meshes:meshes.length,sidecars:5};
}
async function run() {
    const src=path.resolve(process.argv[2]);
    const input=fs.readFileSync(src);
    const {doc,maps}=parse(input);
    assert.equal(doc.materials.length,1);
    const original=Object.fromEntries(Object.entries(maps).map(([k,b])=>[k,png(b)]));
    const report={source:src,sha256:hash(input),targets:{}};
    const save=()=>fs.writeFileSync(path.join(dir,'report.json'),JSON.stringify(report,null,2));
    for (const [target,[shader,units,layout,dx]] of Object.entries(targets)) {
        const file=path.join(dir,target+'.glb');
        const output=JSON.parse(execFileSync(exe,['convert',src,'-o',file,'--preset',target]));
        const bytes=fs.readFileSync(file);
        const {issues,validatorVersion}=await validator.validateBytes(new Uint8Array(bytes),{uri:path.basename(file)});
        assert.equal(issues.numErrors+issues.numWarnings,0,JSON.stringify(issues));
        const glb=parse(bytes);
        assert.deepEqual(glb.maps,maps);
        for(const k of ['meshes','materials','textures','nodes','samplers']) assert.deepEqual(glb.doc[k],doc[k]);
        const m=JSON.parse(fs.readFileSync(output.preset.material_bindings));
        assert.deepEqual([m.target,m.shader,m.units_per_metre,m.layout,m.normal_y],[target,shader,units,layout,dx?'negative':'positive']);
        assert.deepEqual(m.bindings.map(x=>x.material),doc.materials);
        const binding=m.bindings[0].maps;
        const expected=layout==='split'?['ao','roughness','metallic']:[layout+'_2'];
        assert.deepEqual(Object.keys(binding).sort(),['base_color','normal',...expected].sort());
        const hashes={};
        for(const [key,v] of Object.entries(binding)) {
            assert.equal(v.space,key==='base_color'?'sRGB':'data');
            assert.equal(path.basename(v.file),v.file);
            const image=fs.readFileSync(path.join(dir,v.file));
            hashes[key]=hash(image);
            const data=png(image);
            const src=original[key] || original.orm;
            // Compare all four components; grayscale PNGs are expanded by pngjs.
            const channels={base_color:[0,1,2,3],normal:[0,dx?-2:1,2,3],metallic:[2,2,2,4],roughness:[1,1,1,4],ao:[0,0,0,4],orm_2:[0,1,2,4],mask_2:[2,0,4,-2]}[key];
            for(let i=0;i<data.length;i++) {
                const c=channels[i&3], off=i&~3;
                const value=c===4?255:c===-2?255-src[off+1]:src[off+c];
                if(data[i]!==value) throw Error(`${target}/${key} byte ${i}: ${data[i]} != ${value}`);
            }
        }
        report.targets[target]={validatorVersion,errors:issues.numErrors,warnings:issues.numWarnings,sha256:hash(bytes),maps:hashes,host:null};
        console.log(target,layout,'files OK'); save();
    }
    const binding=JSON.parse(fs.readFileSync(path.join(dir,'three_js.three_js.json'))).bindings[0].maps;
    report.targets.three_js.host=await three(fs.readFileSync(path.join(dir,'three_js.glb')),binding); save();
    for(const [target,cmd,args] of [
        ['blender',process.env.BLENDER,['--background','--factory-startup','--python-exit-code','1','--python',path.join(__dirname,'preset_blender.py'),'--',dir]],
        ['godot',process.env.GODOT,['--headless','--path',dir,'--script',path.join(__dirname,'preset_godot.gd'),'--',dir]]
    ]) {
        if(!cmd) continue;
        if(target==='godot') fs.writeFileSync(path.join(dir,'project.godot'),'config_version=5\n');
        execFileSync(cmd,args,{stdio:'inherit',timeout:90000});
        const result=JSON.parse(fs.readFileSync(path.join(dir,target+'-host.json')));
        assert.ok(result.version && result.meshes===1 && result.sidecars===(target==='godot'?3:5));
        report.targets[target].host=result; save();
    }
    console.log(Object.fromEntries(Object.entries(report.targets).map(([k,v])=>[k,v.host])));
}
run().catch(e=>{console.error(e); process.exitCode=1;});
