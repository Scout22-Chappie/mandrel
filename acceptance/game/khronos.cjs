// Use the same pinned Khronos installation as the exchange acceptance tests.
const fs = require('node:fs');
const {createHash} = require('node:crypto');
const validator = require('../../tmp/exchange-tools/node_modules/gltf-validator');

async function validate(paths) {
    if (!paths.length) throw new Error('Expected GLB paths');
    const hashes = {};
    for (const uri of paths) {
        const bytes = fs.readFileSync(uri);
        hashes[uri] = createHash('sha256').update(bytes).digest('hex');
        const report = await validator.validateBytes(bytes, {uri, maxIssues: 0});
        fs.writeFileSync(`${uri}.khronos.json`, JSON.stringify(report, null, 2));
        const {numErrors, numWarnings, messages} = report.issues;
        if (numErrors || numWarnings) {
            console.error(uri, messages.filter(m => m.severity <= 1));
            process.exitCode = 1;
        }
    }
    console.log(JSON.stringify(hashes));
}
validate(process.argv.slice(2));
