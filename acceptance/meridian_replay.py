"""Replay both poses on hardware from the saved bake and verify every frame."""
from hashlib import sha256
from pathlib import Path
import json
import subprocess

root = Path(__file__).resolve().parents[1]
directory = root / "models/meridian"
project = root / "examples/meridian"
views = project / "views.json"
assert (directory / "meridian.json").read_bytes() == (project / "meridian.json").read_bytes()
before = {p.name: sha256(p.read_bytes()).hexdigest() for p in directory.glob("*.png")}
key = json.loads((directory / "export.json").read_bytes())["bake_key"]
rows = json.loads(views.read_bytes())
result = subprocess.run([root / "target/release/mandrel.exe", "render-set", "meridian.json", views],
                        cwd=directory, stdout=subprocess.PIPE, check=True)
reports = json.loads(result.stdout)
for row, report in zip(rows, reports, strict=True):
    name = row[row.index("-o")+1]
    assert report["output"] == name and report["pose"] == row[row.index("--pose")+1]
    assert report["pass"] == row[row.index("--pass")+1]
    assert report["adapter"]["actual"] == "hardware" and report["foreground_pixels"] > 0
    assert report["bake_key"] == key
    if report["pass"] == "shaded":
        assert report["lighting"]["hdr"] == "procedural_studio"
    data = (directory / name).read_bytes()
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    report["sha256"] = sha256(data).hexdigest()
    if name in before:
        assert before[name] == report["sha256"], name
    (directory / name).with_suffix(".json").write_text(json.dumps(report, indent=2))
(directory / "renders.json").write_text(json.dumps(reports, indent=2))
print(len(reports), "hardware views verified,", len(before), "previous PNGs byte-identical")
