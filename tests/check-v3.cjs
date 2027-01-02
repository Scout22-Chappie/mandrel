const {parseDocument}=require("./exact/legacy.cjs");
// Compare the accepted binaries against current exports without checking
// out another worktree. The tree IDs in V3-baseline.txt pin the exact inputs.
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const fs = require("node:fs");
const trees = fs.readFileSync("V3-baseline.txt", "utf8").trim().split(/\r?\n/);
const git = (...args) => execFileSync("git", args, {maxBuffer:180*1024*1024});
function parse(bytes) {
    const end=20+bytes.readUInt32LE(12);
    const doc=parseDocument(bytes.subarray(20,end));
    return {doc, view(i) {
        const v=doc.bufferViews[i];
        const offset=end+8+(v.byteOffset??0);
        return bytes.subarray(offset,offset+v.byteLength);
    }};
}
function check(tree,dir,file) {
    const a=parse(git("show",tree+":"+file)), b=parse(fs.readFileSync(dir+"/"+file));
    for (const field of ["meshes","nodes","scenes","accessors"])
        assert.deepEqual(b.doc[field],a.doc[field],file+" "+field);
    const views=new Set(a.doc.accessors.map(acc=>acc.bufferView));
    for (const id of views) {
        assert.deepEqual(b.doc.bufferViews[id],a.doc.bufferViews[id]);
        assert.ok(a.view(id).equals(b.view(id)),file+" buffer "+id);
    }
    // Carbon shading changed intentionally. For other materials, only
    // metallic rounding in ORM may change after HLSL recompilation.
    for (const image of a.doc.images) {
        if (image.name.startsWith("carbon.") || image.name.split(".").at(-1)==="orm") continue;
        const other=b.doc.images.find(i=>i.name===image.name);
        assert.ok(a.view(image.bufferView).equals(b.view(other.bufferView)),file+" "+image.name);
    }
    console.log(file, views.size, "identical geometry and UV buffer views");
}
let checked=0;
for(const line of trees) {
    const m=line.match(/^040000 tree ([0-9a-f]+)\t(models\/0[1-4]_.*)$/);
    if(!m)continue;
    const [,tree,dir]=m;
    const files=git("ls-tree","--name-only",tree).toString().trim().split("\n");
    for(const file of files.filter(name=>name.endsWith(".glb"))) {
        check(tree,dir,file);
        checked++;
    }
}
assert.equal(checked,5);
