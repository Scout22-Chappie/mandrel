"""Compare Meridian against the independent, previously delivered GLB. Write only to target."""
from hashlib import sha256
import json
import os
from pathlib import Path
from struct import unpack_from
import subprocess
import tempfile
from rgba import read_png
from mgb_oracle import Asset

root = Path(__file__).resolve().parents[1]
exe = root / "target/release/mandrel.exe"
work = Path(tempfile.mkdtemp(prefix="exchange-", dir=root / "target"))
print(work, flush=True)


def cli(*args):
    return json.loads(subprocess.check_output([exe, *args]), parse_float=str)


def streams(path):
    data = path.read_bytes()
    end = 20 + unpack_from("<I", data, 12)[0]
    doc = json.loads(data[20:end], parse_float=str)
    payload = memoryview(data)[end+8:]

    def extract(v):
        item = doc["bufferViews"][v["bufferView"]]
        start = item.get("byteOffset", 0)
        return item, payload[start:start+item["byteLength"]]

    result = []
    for a in doc["accessors"]:
        item, view = extract(a)
        width = {5121: 1, 5123: 2, 5125: 4, 5126: 4}[a["componentType"]]
        size = width * dict(SCALAR=1, VEC2=2, VEC3=3, VEC4=4, MAT4=16)[a["type"]]
        stride = item.get("byteStride", size)
        start = a.get("byteOffset", 0)
        h = sha256()
        if stride == size:
            h.update(view[start:start + size*a["count"]])
        else:
            for i in range(start, start + stride*a["count"], stride):
                h.update(view[i:i+size])
        result.append(h.hexdigest())
    return doc, result, [sha256(extract(i)[1]).hexdigest() for i in doc.get("images", [])]


base = root / "models/meridian/meridian.mgb"
glb = work / "meridian.glb"
report = cli("convert", base, "-o", glb)
old, acc, images = streams(base.with_suffix(".glb"))
new, actual, embedded = streams(glb)
assert acc == actual and images == embedded
for k in ["meshes", "skins", "animations", "textures", "samplers"]:
    assert new[k] == old[k], k
assert [(x.get("mesh"), x.get("skin"), x.get("children")) for x in old["nodes"]] == [
    (x.get("mesh"), x.get("skin"), x.get("children")) for x in new["nodes"]]
roundtrip = work / "reopened.mgb"
cli("convert", glb, "-o", roundtrip)
def header(path):
    with path.open("rb") as f:
        length = unpack_from("<I", f.read(20), 12)[0]
        return json.loads(f.read(length))


def map_hashes(path, doc):
    result = []
    with path.open("rb") as f:
        start = 28 + unpack_from("<I", f.read(20), 12)[0]
        for image in doc["images"]:
            view = doc["bufferViews"][image["bufferView"]]
            f.seek(start + view.get("byteOffset", 0))
            png = f.read(view["byteLength"])
            assert image["mimeType"] == "image/png"
            assert png[:8] == b"\x89PNG\r\n\x1a\n"
            assert unpack_from(">IIBB", png, 16) == (4096, 4096, 8, 2)
            result.append(sha256(png).hexdigest())
    return result


master_doc, imported_doc = header(base), header(roundtrip)
for k in ["materials", "nodes", "skins", "animations", "meshes", "textures", "scenes"]:
    assert master_doc[k] == imported_doc[k], k
report["matching_materials"] = len(master_doc["materials"])
assert report["matching_materials"] == 17 and len(images) == 6
assert map_hashes(base, master_doc) == images == map_hashes(roundtrip, imported_doc)
report["embedded_image_sha256"] = {v["name"]: h for v, h in zip(master_doc["images"], images)}
report["native_audit"] = Asset(roundtrip.read_bytes()).audit()
cli("convert", roundtrip, "-o", work / "again.glb")
assert glb.read_bytes() == (work / "again.glb").read_bytes()
report.update(matching_accessors=len(acc), matching_images=len(images), sha256=sha256(glb.read_bytes()).hexdigest())
(work / "exchange.json").write_text(json.dumps(report, indent=2))
print(json.dumps(report), flush=True)

# The same physical GPU and camera see the native file and the reimported binary32 geometry.
keys = [dict(node=i, primitive=0) for i, n in enumerate(new["nodes"]) if "mesh" in n]
cam = dict(target_mm=[0, 950, 0], yaw_deg=0, pitch_deg=0, roll_deg=0,
           principal_px=[128, 128], lens=dict(kind="ortho", px_per_mm="0.1171875"), calibrated=True)
def review(name, file, pose=None):
    spec = dict(keys=keys, camera=cam, size=[256,256], adapter="hardware", sheet=str(work / (name+".png")))
    if pose:
        spec["pose"] = pose
    job = work / (name+".json")
    job.write_text(json.dumps([dict(op="open", path=str(file)), dict(op="review", spec=spec)]).replace('"0.1171875"', '0.1171875'))
    r = cli("studio",job)["results"][-1]
    assert r["adapter"]["actual"] == "hardware" and r["coverage"] > 0
    (work / (name+"-report.json")).write_text(json.dumps(r, indent=2))
    print(name, r["adapter"], r["coverage"], r["readback_fingerprint"],flush=True)
    return (work / (name+".png")).read_bytes()


def changes(master, converted):
    shape, a = read_png(master)
    dims, b = read_png(converted)
    assert shape == dims == (512,512,8,6)
    stats = {k: dict(pixels=0, max_code_delta=0) for k in ["clay","silhouette","depth","part_id"]}
    for i in range(0,len(a),4):
        if a[i:i+4] == b[i:i+4]:
            continue
        x, y = i//4 % 512, i//4//512
        row = list(stats.values())[2*(y//256)+x//256]
        row["pixels"] += 1
        row["max_code_delta"] = max(row["max_code_delta"], *(abs(a[j]-b[j]) for j in range(i,i+4)))
    return stats


# Independent reference at the destination precision. Also record every
# cross-precision difference separately so the Q master is never conflated
# with its rounded binary32 representation.
for label, pose in [("bind",None),("action",dict(animation=0,time_s=1))]:
    original = review(label+"-native",base,pose)
    historical = review(label+"-reference",base.with_suffix(".glb"),pose)
    converted = review(label+"-roundtrip",roundtrip,pose)
    assert historical == converted, label
    delta = changes(original, converted)
    report[label] = dict(historical_glb_pixel_exact=True, native_pixel_exact=original==converted, differences=delta)
    (work / "exchange.json").write_text(json.dumps(report, indent=2))
    print(label,delta,flush=True)
    assert all(delta[k]["pixels"] == 0 for k in ["silhouette","depth","part_id"])


# The hardware-only Rust harness uses Studio's reader and deformation data,
# then feeds the imported attributes and PNGs through the native PBR renderer.
# It writes only to this run's directory; a stale result cannot satisfy the test.
subprocess.run([
    "cargo", "test", "--locked", "--release", "-p", "mandrel", "--bin", "mandrel",
    "--features", "hardware-tests",
    "studio::glb::pose::meridian_pbr::full_material_roundtrip", "--",
    "--exact", "--ignored", "--nocapture", "--test-threads=1",
], cwd=root, env=dict(os.environ, MANDREL_EXCHANGE_DIR=str(work)), check=True)
pbr = json.loads((work / "pbr.json").read_bytes(), parse_float=str)
assert pbr["adapter"]["actual"] == "hardware"
assert set(pbr["bindings"]["images"]) == set(report["embedded_image_sha256"])
for pose in ("bind", "action"):
    for view in ("front", "materials"):
        for label in ("native", "reference", "roundtrip"):
            frame = pbr[label][pose][view]
            path = work / f"pbr-{pose}-{label}-{view}.png"
            assert Path(frame["output"]) == path
            assert frame["adapter"] == pbr["adapter"] and frame["foreground_pixels"] > 0
            if view == "materials":
                assert len(frame["material_pixels"]) == 17 and min(frame["material_pixels"]) > 0
            frame["png_sha256"] = sha256(path.read_bytes()).hexdigest()
        assert pbr["reference"][pose][view]["png_sha256"] == pbr["roundtrip"][pose][view]["png_sha256"]
report["pbr"] = pbr
(work / "exchange.json").write_text(json.dumps(report, indent=2))
print(json.dumps({"output": str(work), "adapter": pbr["adapter"],
                  "pbr_differences": pbr["differences"]}), flush=True)
