const {parseDocument}=require("./exact/legacy.cjs");
// Exercise both acceptance paths with one Release binary. Validate fresh
// exports by byte equality before the asset-specific Khronos/geometry audits.
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const work = path.join("target", "unified");
fs.mkdirSync(work, {recursive:true});
const cli = (args) => parseDocument(execFileSync("target/release/mandrel.exe", args,
    {maxBuffer: 32 * 1024 * 1024}));
const read = file => parseDocument(fs.readFileSync(file));
const assets = [
    ["01_desk_lamp", "lamp"],
    ["02_cine_lens_rig", "rig"],
    ["03_hydraulic_disc_caliper", "caliper"],
    ["04_coilover_suspension", "coilover"],
    ["04_coilover_suspension", "coilover", ".stroke_mm-24"],
    ["05_parallel_servo_gripper", "gripper"],
    ["char_01_field_ranger", "ranger"],
];
for (const [folder,name,suffix=""] of assets) {
    const base="models/"+folder+"/", spec=base+name+".json", stem=name+suffix;
    const args=suffix ? ["--set","stroke_mm=24"] : [];
    const report=cli(["inspect",spec,...args]);
    const saved=read(base+"inspect"+suffix+".json");
    const manifest=read(base+stem+".maps/manifest.json");
    const grade=name==="ranger"?"character":"production";
    assert.equal(report.quality_gate.grade,grade);
    assert.equal(Object.keys(report.quality_gate.textures).length,manifest.atlas_count);
    for(const field of ["total","uv","parts","assembly","motion","quality_gate","skinning"])
        assert.deepEqual(report[field],saved[field],stem+" "+field);
    if(grade==="character") {
        const idle=cli(["inspect",spec,"--pose","idle"]);
        assert.deepEqual(idle,read(base+"inspect.idle.json"));
        assert.equal(idle.skinning.pose,"idle");
        assert.equal(report.skinning.pose,"bind");
        assert.equal(idle.skinning.joints,report.skinning.joints);
    }
    const file=path.join(work,stem+".mgb");
    const exported=cli(["export",spec,...args,"-o",file]);
    assert.deepEqual(exported.quality_gate,report.quality_gate);
    assert.equal(exported.bake_key,manifest.key);
    execFileSync("python",["-B","acceptance/golden_integer.py",base+stem+".glb",file],{stdio:"inherit"});
    console.log(stem,grade,report.parts.length,"parts",exported.bytes,"bytes");
}
for(const script of ["tests/validate-glb.cjs","models/char_01_field_ranger/validate.cjs"])
    execFileSync(process.execPath,[script],{stdio:"inherit"});
for(const [folder,,suffix=""] of assets) {
    const {issues}=read("models/"+folder+"/gltf-validation"+suffix+".json");
    assert.equal(issues.numErrors,0);
    assert.equal(issues.numWarnings,0);
}
