"""Exercise real cross-face windows on a doubly curved native test surface."""
import json
from pathlib import Path
import subprocess
import time

root = Path(__file__).resolve().parents[1]
exe = root / "target/release/mandrel.exe"
directory = root / "models/meridian/evidence/surface"
directory.mkdir(exist_ok=True, parents=True)
n = 256
segments = []
for row in range(32, 96, 4):
    for col in range(n):
        a = 1 + row*n + col
        b = 1 + row*n + (col+1) % n
        segments.append(dict(vertices=[a, a+n, b+n], barycentric=[
            [0.5, 0.25, 0.25], [0.125, 0.5, 0.375]]))
node = dict(op="surface_stroke", part="shell", radius_mm=3.5, hardness=0.5, segments=segments)
project = dict(
    bake=dict(resolution=256, bit_depth=8, ao_samples=1, seed=223, ao_radius=0.005, edge_width=0.001),
    materials=[dict(id="enamel", color=[74,120,152], graph=dict(
        nodes=dict(belt=node), outputs=dict(metallic="belt")))],
    parts=[dict(part_id="shell", material="enamel",
                shape=dict(type="sphere", radius=0.04, segments=n, rings=128))])
(directory / "shell.json").write_text(json.dumps(project, separators=(",", ":")))
timing = {}


def run(command, *args):
    start = time.monotonic_ns()
    result = subprocess.run([exe, command, "shell.json", *args], cwd=directory,
                            check=True, stdout=subprocess.PIPE)
    timing[command] = (time.monotonic_ns()-start)//1000000
    (directory / (command+".json")).write_bytes(result.stdout)
    return json.loads(result.stdout)


info = run("inspect")
table = info["graphs"]["enamel"]["surface_strokes"]["belt"]
assert table["faces"] == info["total"]["triangles"] == 65024
assert table["bytes"] == 128*(table["records"] + (table["faces"]+31)//32)
assert table["records"] > 4*len(segments)
legacy = 128*(4*table["records"] + table["faces"])
print(table, legacy, timing, flush=True)
assert legacy > 128*1024*1024
manifest = run("bake", "--adapter", "hardware")
assert manifest["adapter"]["actual"] == "hardware" and manifest["covered_texels"] > 0
orm = manifest["statistics"]["ranges"]["orm"]
assert orm["min_rgb8"][2] == 0 and orm["max_rgb8"][2] == 255, orm
image = run("render", "--adapter", "hardware", "--pass", "metallic", "--view", "front",
            "--size", "512", "-o", "belt.png")
assert image["adapter"]["actual"] == "hardware" and image["foreground_pixels"] > 0
evidence = dict(adapter=manifest["adapter"], table=table, legacy_bytes_for_same_records=legacy,
                segments=len(segments), covered_texels=manifest["covered_texels"], ms=timing,
                metallic_range=[orm["min_rgb8"][2],orm["max_rgb8"][2]])
(directory / "measurements.json").write_text(json.dumps(evidence, indent=2))
print(evidence)
