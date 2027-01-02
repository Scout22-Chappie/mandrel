const fs = require("node:fs");
const path = require("node:path");
const validator = require("gltf-validator");
const input = process.argv[2];
validator.validateBytes(new Uint8Array(fs.readFileSync(input)), { uri: path.basename(input) }).then(r => {
    fs.writeFileSync(path.join(path.dirname(input), "khronos.json"), JSON.stringify(r, null, 2));
    console.log(r.validatorVersion, r.issues.numErrors, r.issues.numWarnings);
    if (r.issues.numErrors || r.issues.numWarnings) process.exitCode = 1;
});
