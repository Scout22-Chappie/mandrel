"""Local Studio compute raster oracle. The reference image supplies the canvas only."""
from pathlib import Path
import argparse
import hashlib
import json
import random
import secrets
import subprocess
import time

from integer_oracle import decode, require


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(exe, folder, name, data, studio=True):
    job = folder / (name + ".json")
    job.write_text(json.dumps(data, indent=2))
    start = time.perf_counter_ns()
    process = subprocess.run([exe, *(["studio"] if studio else []), job.name],
                             cwd=folder, capture_output=True)
    elapsed = time.perf_counter_ns() - start
    require(process.returncode == 0, process.stderr.decode())
    (folder / (name + ".log")).write_bytes(process.stdout)
    return json.loads(process.stdout, parse_float=str), elapsed


def rectangle(x, y, right, bottom):
    return [[x, y], [right, y], [right, bottom], [x, bottom]]


def verify(data, size, regions, order):
    w, h = size
    dims, pixels = decode(data)
    require(dims == [2*w, 2*h], "sheet size")
    verify_pixels(pixels, size, regions, order)
    return pixels


def verify_pixels(pixels, size, regions, order):
    w, h = size
    for y in range(h):
        for x in range(w):
            def inside(r):
                return r[0][0] <= x < r[2][0] and r[0][1] <= y < r[2][1]

            front, hole, back = map(inside, regions)
            visible = 0 if front and not hole else 1 if back else None
            offset = 4*(2*w*y+x)
            clay, mask, depth, part = (pixels[k:k+4] for k in
                (offset, offset+4*w, offset+8*w*h, offset+8*w*h+4*w))
            if visible is None:
                require(not any(clay+mask+depth+part), (x, y, "background"))
                continue
            require(clay[3] == 255 and min(clay[:3]) > 0, (x, y, "shading"))
            require(mask == bytes([255])*4, (x, y, "coverage"))
            require(part == bytes([order.index(visible)+1, 0, 0, 255]), (x, y, "ID"))
            # Slabs occupy [-2,2] and [6,10] in camera depth. Projection
            # includes two percent of the total span at either end.
            level = (255*(12*102 - 800*visible) + 624)//1248
            require(depth[3] == 255 and all(abs(v-level) <= 1 for v in depth[:3]),
                    (x, y, "depth", list(depth), level))


def fault_tests(pixels, size, regions, order):
    w, h = size
    front, hole, back = regions
    offset = lambda point: 4*(point[1]*2*w+point[0])
    faults = {"foreground_alpha": (offset(front[0])+3, 0),
              "missing_coverage": (offset(back[0])+w*4, 0),
              "depth_spike": (offset(front[0])+8*w*h, 0),
              "filled_hole": (offset(hole[0])+8*w*h+4*w, order.index(0)+1),
              "hidden_face": (offset(back[0])+8*w*h+4*w, order.index(1)+1),
              "background": (4*w, 255)}
    for label, (index, value) in faults.items():
        altered = bytearray(pixels)
        require(altered[index] != value, f"ineffective fault {label}")
        altered[index] = value
        try:
            verify_pixels(altered, size, regions, order)
        except ValueError as err:
            require(isinstance(err.args[0], tuple), f"unexpected diagnostic {err}")
        else:
            raise ValueError("missed " + label)
    return list(faults)


def evaluate(args):
    rng = random.Random(args.seed)
    exe, integer = args.binary.resolve(), args.integer.resolve()
    root = args.directory.resolve()
    root.mkdir(parents=True, exist_ok=False)
    before = [digest(p) for p in (exe, integer)]
    results = []
    rejected = []
    for case in range(3):
        w, h = rng.randrange(121, 190), rng.randrange(89, 144)
        camera = dict(calibrated=True, lens=dict(kind="ortho", px_per_mm=2),
                      pitch_deg=0, yaw_deg=0, roll_deg=0, principal_px=[w//2, h//2],
                      target_mm=[0, 0, 0])
        frame = f"canvas-{case}.png"
        job = dict(solids=[dict(id="canvas", rgb=[110,125,177], max_error_pm=0,
                   shape=dict(type="prism", height_nm=1000,
                              ring_nm=rectangle(0, 0, 12000, 9000)))],
                   render=dict(size=[w, h], adapter=args.adapter, origin_nm=[-2000, -2000],
                               step_nm=250, path=frame))
        canvas, _ = run(integer, root, f"canvas-{case}", job, False)
        device = canvas["render"]["adapter"]
        require(device["requested"] == device["actual"] == args.adapter and device["name"].strip(), device)
        regions = (rectangle(5, 4, 3*w//4, 3*h//4),
                   rectangle(w//3, h//3, w//2, h//2),
                   rectangle(w//4, h//4, w-7, h-6))
        commands = [dict(op="reference_open", id="ortho", image=frame),
                    dict(op="camera_lock", reference="ortho", camera=camera)]
        for i, (outer, holes) in enumerate([(regions[0], [regions[1]]), (regions[2], [])]):
            part = f"part{rng.getrandbits(48)}"
            ids = []
            for j, points in enumerate([outer, *holes]):
                k = rng.randrange(4)
                ring = points[k:] + points[:k]
                ids.append(part + "." + str(j))
                commands.append(dict(op="redline_draw", reference="ortho", part=part,
                                id=ids[-1], points_px=ring, closed=True, required=True,
                                role="hole" if j else "outer"))
            commands += [dict(op="redline_lock", ids=ids),
                         dict(op="blockout", method="extrude", outer=ids[0],
                              part=part, holes=ids[1:], bind=True, thickness_mm=4, center_mm=8*i)]
        for order in ([0,1], [1,0]):
            name = f"review-{case}-{order[0]}-{args.adapter}"
            sheet = name + ".png"
            spec = dict(keys=[dict(node=i, primitive=0) for i in order],
                        camera=camera, size=[w,h], adapter=args.adapter, sheet=sheet)
            result, ns = run(exe, root, name, commands + [dict(op="review", spec=spec)])
            actual = result["results"][-1]["adapter"]
            require(actual == device, f"canvas/review device mismatch: {device}, {actual}")
            pixels = verify((root/sheet).read_bytes(), [w,h], regions, order)
            if not rejected:
                rejected = fault_tests(pixels, [w,h], regions, order)
            results.append(dict(frame=name, size=[w,h], adapter=actual,
                                sha256=digest(root/sheet), process_ns=ns))
    require([digest(p) for p in (exe, integer)] == before, "executables changed")
    (root/"evidence.json").write_text(json.dumps(dict(seed=args.seed, binaries=before,
         frames=results, detected_corruptions=rejected, independent_holdout="pending"),indent=2))
    print("Verified",len(results),"Studio frames with holes, occlusion and reordered parts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("integer", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("adapter", choices=("hardware",))
    parser.add_argument("--seed", type=int, default=secrets.randbits(62))
    evaluate(parser.parse_args())

