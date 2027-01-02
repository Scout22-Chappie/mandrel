"""Audit the original Mandrel streams, then encode a glTF copy for Khronos."""
import subprocess
from hashlib import sha256
import json
from pathlib import Path
from sys import argv
from mgb_oracle import Asset, require


def convert(path):
    asset = Asset(path.read_bytes())
    report = asset.audit()
    doc = asset.doc
    skin, = doc["skins"]
    joints = skin["joints"]
    parents = {j: i for i, n in enumerate(doc["nodes"]) for j in n.get("children", [])}
    bind = {}
    error = 0
    for i, inv in zip(joints, asset.rows(skin["inverseBindMatrices"]), strict=True):
        node = doc["nodes"][i]
        require(not any(k in node for k in ["scale", "rotation", "matrix"]), "translation rig")
        parent = (0, 0, 0) if i == skin["skeleton"] else bind[parents[i]]
        bind[i] = tuple(x + y for x, y in zip(parent, node["translation"], strict=True))
        expected = (1,0,0,0,0,1,0,0,0,0,1,0,*(-x for x in bind[i]),1)
        error = max(error, max(abs(x-y) for x, y in zip(expected, inv, strict=True)))
    require(error == 0, f"inverse bind mismatch {error}")
    weights = 0
    for mesh in doc["meshes"]:
        for primitive in mesh["primitives"]:
            attr = primitive["attributes"]
            for j, w in zip(asset.rows(attr["JOINTS_0"]), asset.rows(attr["WEIGHTS_0"]), strict=True):
                require(max(j) < len(joints) and sum(w) == 65535, "skin")
                weights += 1
    require(weights == report["vertices"], "unbound mesh")
    report.update(joints=len(bind), inverse_bind_max_error=0, normalized_weights=weights,
                  weight_denominator=65535, animation_channels=len(doc["animations"][0]["channels"]))
    target = path.with_suffix(".glb")
    exe = Path(__file__).resolve().parents[1] / "target/release/mandrel.exe"
    result = subprocess.run([exe, "convert", path, "-o", target], check=True, stdout=subprocess.PIPE)
    report["exchange"] = json.loads(result.stdout)
    report["glb_sha256"] = sha256(target.read_bytes()).hexdigest()
    path.with_name("rig-audit.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report))


if __name__ == "__main__":
    convert(Path(argv[1]))
