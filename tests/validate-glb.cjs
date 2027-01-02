// Standalone Khronos check. Install the validator under target/gltf-check
// as documented in README.md. It is not a build or runtime dependency.
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {word,scale,abs,div,root,pi,sin,exactDocument,parseDocument,positive}=require("./exact/legacy.cjs");
const validator = require("../target/gltf-check/node_modules/gltf-validator");

// The format validator treats UV and normal seams as separate vertices.
// Reassemble the exported topology by exact local POSITION for each part.
function checkSurface(bytes, start, gltf, primitive, part) {
    function stream(id, type) {
        const attr = gltf.accessors[id];
        assert.equal(attr.componentType, type);
        const view = gltf.bufferViews[attr.bufferView];
        const offset = start + view.byteOffset + (attr.byteOffset ?? 0);
        return i => offset + i * (view.byteStride ?? 4);
    }
    const vec = id => {
        const offset = stream(id, 5126);
        return i => [0, 4, 8].map(k => word(bytes,offset(i) + k));
    };
    const at = stream(primitive.indices, 5125);
    const points = new Map(), directed = new Set();
    const position = vec(primitive.attributes.POSITION);
    const normal = vec(primitive.attributes.NORMAL);
    const vertices = Array.from({length:gltf.accessors[primitive.attributes.POSITION].count}, (_, i) => {
        const p = position(i), key = p.join(",");
        if (!points.has(key)) points.set(key, points.size);
        return {p, n:normal(i), id:points.get(key)};
    });
    assert.equal(points.size, part.vertices, part.part_id);
    for (let i = 0; i < 3 * part.triangles; i += 3) {
        const t = [0,1,2].map(k => vertices[bytes.readUInt32LE(at(i+k))]);
        const [x,y,z] = t[1].p.map((v,j) => v - t[0].p[j]);
        const [a,b,c] = t[2].p.map((v,j) => v - t[0].p[j]);
        const nx = y*c - z*b, ny = z*a - x*c, nz = x*b - y*a;
        for (let k = 0; k < 3; k++) {
            const {n,id} = t[k];
            assert.ok(nx*n[0] + ny*n[1] + nz*n[2] > 0, part.part_id);
            directed.add(BigInt(id) * BigInt(points.size) + BigInt(t[(k+1)%3].id));
        }
    }
    assert.equal(directed.size, part.triangles * 3, part.part_id);
    for (const edge of directed) {
        const reverse = (edge % BigInt(points.size)) * BigInt(points.size) + edge / BigInt(points.size);
        assert.ok(directed.has(reverse), part.part_id);
    }
}

// The validator checks the format. This verifies the actual bindings against
// the source bake, including the shared G/B roughness/metallic and R AO map.
function checkBindings(bytes, base, pose) {
    const report = parseDocument(fs.readFileSync(path.join(path.dirname(base), "inspect" + pose + ".json")));
    const manifest = parseDocument(fs.readFileSync(base + ".maps/manifest.json"));
    const end = 20 + bytes.readUInt32LE(12);
    const gltf = parseDocument(bytes.subarray(20, end));
    assert.equal(gltf.nodes.length, report.parts.length);
    if (report.params) {
        assert.deepEqual(gltf.scenes[0].extras.params, report.params);
        assert.deepEqual(manifest.params, report.params);
    }
    const materials = new Map(report.materials.map(m=>[m.id, m]));
    const emissive = new Set(report.parts.filter(p=>materials.get(p.material).emissive.some(v=>v!==0))
        .map(p=>p.uv.atlas ?? "main"));
    const masks = new Set(report.parts.filter(p=>positive(materials.get(p.material).clearcoat?.factor))
        .map(p=>p.uv.atlas ?? "main").filter(k=>(k==="main"?manifest:manifest.atlases[k]).maps.clearcoat));
    assert.equal(gltf.images.length, 3 * manifest.atlas_count + emissive.size + masks.size);
    if (report.motion) checkMotion(bytes,end+8,gltf,exactDocument(bytes.subarray(20,end)),
        exactDocument(fs.readFileSync(path.join(path.dirname(base),"inspect"+pose+".json"))));
    const checked = new Map();
    for (const [i, part] of report.parts.entries()) {
        const node = gltf.nodes[i];
        assert.equal(node.extras.part_id, part.part_id);
        if (part.shared_with) assert.equal(node.mesh,gltf.nodes.find(n=>n.name===part.shared_with).mesh);
        const [primitive] = gltf.meshes[node.mesh].primitives;
        assert.equal(gltf.accessors[primitive.indices].count, 3 * part.triangles);
        checkSurface(bytes, end + 8, gltf, primitive, part);
        const mat = gltf.materials[primitive.material];
        const id = part.uv.atlas ?? "main";
        const set = id === "main" ? manifest : manifest.atlases[id];
        assert.equal(mat.name, manifest.atlas_count === 1 ? part.material : part.material + "@" + id);
        const pbr = mat.pbrMetallicRoughness;
        assert.equal(pbr.metallicRoughnessTexture.index, mat.occlusionTexture.index);
        const slots = {base_color:pbr.baseColorTexture, normal:mat.normalTexture,
            orm:pbr.metallicRoughnessTexture};
        const material = materials.get(part.material);
        if (material.emissive.some(c=>c!==0)) slots.emissive=mat.emissiveTexture;
        else assert.ok(!mat.emissiveTexture,part.part_id);
        if (positive(material.clearcoat?.factor)) {
            assert.ok(gltf.extensionsUsed.includes("KHR_materials_clearcoat"));
            const layer=mat.extensions.KHR_materials_clearcoat;
            if (set.maps.clearcoat) slots.clearcoat=layer.clearcoatTexture;
            assert.deepEqual(layer.clearcoatFactor,material.clearcoat.factor);
            assert.deepEqual(layer.clearcoatRoughnessFactor,material.clearcoat.roughness);
        } else {
            assert.ok(!mat.extensions?.KHR_materials_clearcoat, part.part_id);
        }
        for (const [channel, slot] of Object.entries(slots)) {
            const source = gltf.textures[slot.index].source;
            const file = set.maps[channel].file;
            if (checked.has(source)) {
                assert.equal(checked.get(source), file);
                continue;
            }
            const view = gltf.bufferViews[gltf.images[source].bufferView];
            const start = end + 8 + view.byteOffset;
            const image = bytes.subarray(start, start + view.byteLength);
            assert.equal(image.readUInt32BE(16), set.resolution);
            assert.equal(image.readUInt32BE(20), set.resolution);
            assert.ok(image.equals(fs.readFileSync(path.join(base + ".maps", file))), file);
            checked.set(source, file);
        }
    }
    assert.equal(checked.size, gltf.images.length);
    return checked.size;
}

// Read actual BIN samples, independently reconstruct planar pin coordinates
// and verify both directions, including halfway between consecutive keys.
function checkMotion(bytes,base,g,exact,report) {
    const [anim]=g.animations;
    assert.equal(g.animations.length,1);
    assert.ok(g.meshes.length*100 < g.nodes.length*65);
    function data(id) {
        const a=g.accessors[id], v=g.bufferViews[a.bufferView];
        const width={SCALAR:1,VEC3:3,VEC4:4}[a.type];
        assert.equal(a.componentType,5126);
        const offset=base+v.byteOffset+(a.byteOffset??0);
        return Array.from({length:a.count},(_,i)=>Array.from({length:width},(_,j)=>word(bytes,offset+4*(i*width+j))));
    }
    const tracks={};
    const times=data(anim.samplers[0].input).flat();
    assert.equal(times.length,321);
    assert.equal(times[0],0n);
    assert.equal(times.at(-1),4n*scale);
    assert.ok(times.slice(1).every((v,i)=>v>times[i]));
    const squared=q=>q.reduce((s,x)=>s+x*x,0n);
    const norm=q=>q.map(x=>div(x*scale,root(squared(q))));
    for(const {target,sampler} of anim.channels) {
        const node=g.nodes[target.node],s=anim.samplers[sampler];
        assert.ok(!node.matrix);
        assert.equal(s.interpolation,"LINEAR");
        assert.equal(s.input,anim.samplers[0].input);
        const values=data(s.output);
        assert.equal(values.length,times.length);
        for(const [i,q] of values.entries()) {
            assert.deepEqual(q,values[times.length-1-i]);
            if(target.path==="rotation"){
                const length2=squared(q)*500000n**2n;
                assert.ok(length2>(499999n*scale)**2n && length2<(500001n*scale)**2n);
                if(i)assert.ok(q.reduce((sum,x,j)=>sum+x*values[i-1][j],0n)*100n>99n*scale*scale);
            }
        }
        (tracks[node.name]??={})[target.path]=values;
    }
    let worst=0n;
    for(let k=0;k<641;k++) {
        const step=BigInt(k<=320?k:640-k);
        const sample=(id,path)=>{
            const t=tracks[id]?.[path];
            if(!t)return exact.nodes.find(n=>n.name===id)[path];
            const a=t[k>>1],b=t[(k+1)>>1];
            const m=a.map((v,j)=>div(v+b[j],2n));
            return path==="rotation"?norm(m):m;
        };
        const t=id=>sample(id,"translation"), rot=id=>sample(id,"rotation");
        const degrees=report.motion.range[1];
        const angle=div(step*degrees*pi,320n*360n*scale);
        assert.ok(abs(rot("spindle")[1]+sin(angle))*500000n<scale);
        const turns=320n*360n*250n;
        assert.ok(abs((t("nut")[1]-t0())*turns+step*degrees)*100000000n<scale*turns);
        function t0(){return tracks.nut.translation[0][1];}
        for(const [side,sign] of [["L",-1n],["R",1n]]){
            const jaw=t(side+".jaw");
            assert.ok(abs(rot(side+".jaw")[2])*10000000n<scale);
            if(k===0||k===320)assert.ok(abs(sign*jaw[0]*10000n-(115n+(k===0?380n:40n))*scale)*1000n<scale);
            for(const [bar,len] of [["inner",50n],["outer",50n],["push",58n]]){
                const id=side+bar+".front";
                const [x,y]=t(id),[,,z,w]=rot(id);
                // Common denominator 10000 * scale^2 for reconstructed pin locations.
                const a=sign*(bar==="push"?85n:bar==="inner"?220n:380n)*scale;
                const b=bar==="push"?t("nut")[1]:0n;
                const bx=jaw[0]*10000n+sign*(bar==="outer"?80n:-80n)*scale;
                const dx=-z*w*len*10n,dy=(scale*scale/2n-z*z)*len*10n;
                const e1=squared([(x*10000n-a)*scale-dx,(y-b)*10000n*scale-dy]);
                const e2=squared([(x*10000n-bx)*scale+dx,(y-jaw[1])*10000n*scale+dy]);
                const error=e1>e2?e1:e2;
                if(error>worst)worst=error;
                const bound=10000n*scale*scale;
                assert.ok(k%2?error*1000000n**2n<9n*bound**2n:error*20000000n**2n<bound**2n,id+" squared pin error "+error);
            }
        }
    }
    console.log({nodes:g.nodes.length,meshes:g.meshes.length,channels:anim.channels.length,keys:times.length,worstPinErrorMm:String(root(worst))+"/"+String(10n*scale*scale)});
}
async function validate() {
    for (const [name,pose=""] of [
        ["01_desk_lamp/lamp"],
        ["02_cine_lens_rig/rig"],
        ["03_hydraulic_disc_caliper/caliper"],
        ["04_coilover_suspension/coilover"],
        ["04_coilover_suspension/coilover",".stroke_mm-24"],
        ["05_parallel_servo_gripper/gripper"],
        ["sdf_01_athletic_sneaker/sneaker"]
    ]) {
        if (process.argv.length>2 && !process.argv.slice(2).some(prefix=>name.startsWith(prefix))) continue;
        const file = path.resolve(__dirname, "../models", name + pose + ".glb");
        const bytes = fs.readFileSync(file);
        const result = await validator.validateBytes(new Uint8Array(bytes), {
            uri: path.basename(file),
            writeTimestamp: false
        });
        const { numErrors, numWarnings } = result.issues;
        const report = path.join(path.dirname(file), "gltf-validation" + pose + ".json");
        fs.writeFileSync(report, JSON.stringify(result, null, 2) + "\n");
        if (numErrors || numWarnings) throw new Error("See " + report);
        console.log(name + pose, { numErrors, numWarnings, bytes:bytes.length,
            verifiedImages:checkBindings(bytes, file.slice(0,-4), pose) });
    }
}
validate().catch(error => {
    console.error(error);
    process.exitCode = 1;
});
