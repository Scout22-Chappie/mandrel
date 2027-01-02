"""Development oracle for stored nanometre solids. No production reports as input."""
import argparse
from collections import Counter
from hashlib import sha256
from itertools import pairwise
from fractions import Fraction
import json
from pathlib import Path
import random
import secrets
import subprocess
import time


def require(value, message):
    if not value:
        raise ValueError(message)


def forbidden(token):
    raise ValueError("non-integer token " + token)


def read(path):
    return json.loads(path.read_bytes(), parse_float=forbidden, parse_constant=forbidden)


def vector(a, b):
    return [x-y for x, y in zip(a, b, strict=True)]


def check(asset, expected):
    require(asset["format"] == "mandrel-nm-1", "units")
    parts = asset["parts"]
    require(len(parts) == len(expected) and {m["id"] for m in parts} == expected.keys(), "part IDs")
    for mesh in parts:
        spec = expected[mesh["id"]]
        vertices = mesh["vertices_nm"]
        faces = mesh["faces"]
        require(mesh["rgb"] == spec["rgb"], "appearance")
        require(all(len(p) == 3 and all(type(x) is int and -(1<<63) <= x < (1<<63)
                                       for x in p) for p in vertices), "coordinate encoding")
        require(len(set(map(tuple, vertices))) == len(vertices), "vertex collision")
        require(set(map(tuple, vertices)) == spec["points"], "vertex positions")
        oriented = Counter()
        volume2 = 0
        for f in faces:
            require(len(f) == 3 and len(set(f)) == 3 and
                    all(type(i) is int and 0 <= i < len(vertices) for i in f), "index")
            oriented.update(pairwise(f + f[:1]))
            a,b,c = (vertices[i] for i in f)
            u,v = vector(b,a),vector(c,a)
            n = [u[k-2]*v[k-1]-v[k-2]*u[k-1] for k in range(3)]
            require(any(n), "zero triangle")
            # Divergence theorem for F=(x,0,0). Integrate each triangle
            # using its barycentre. Three times twice the volume is integral.
            volume2 += (a[0]+b[0]+c[0])*n[0]
        require(all(n == 1 and oriented[b,a] == 1 for (a,b),n in oriented.items()), "oriented edge")
        require(len(vertices) - len(oriented)//2 + len(faces) == 2, "Euler characteristic")
        require(volume2 == 6 * spec["volume"], "signed volume")


def rejected(asset, expected):
    try:
        check(asset, expected)
    except ValueError:
        return
    raise AssertionError("corruption was accepted")


def run(binary, directory, seed):
    directory.mkdir(exist_ok=False, parents=True)
    rng = random.Random(seed)
    digest = sha256(binary.read_bytes()).hexdigest()
    expected = {}
    solids = []
    edits = []
    for index in range(24):
        name = f"p-{rng.getrandbits(60)}"
        rgb = [rng.randrange(256) for _ in range(3)]
        a,b,c = [2*rng.randrange(100,100000) for _ in range(3)]
        if index % 2:
            # Four equatorial points and the two poles form a regular octahedron.
            shape = dict(type="sphere", radius_nm=a, segments=4, rings=2)
            points = [[s*a if k == i else 0 for k in range(3)] for i in range(3) for s in [-1,1]]
            volume = Fraction(4*a**3,3)
        else:
            ring = [[0,0],[2*a,0],[2*a,b],[a,b],[a,3*b],[0,3*b]]
            i = rng.randrange(len(ring))
            ring = ring[i:]+ring[:i]
            shape = dict(type="prism",ring_nm=ring,height_nm=c)
            points = [(x,y,z) for x,z in ring for y in [-c//2,c//2]]
            volume = 4*a*b*c
        offset = [rng.randrange(-(1<<61),1<<61) for _ in range(3)]
        edits.append(dict(part_id=name,matrix=[[0,0,-1],[0,1,0],[-1,0,0]],divisor=1,offset_nm=offset))
        points = {(offset[0]-z,offset[1]+y,offset[2]-x) for x,y,z in points}
        expected[name] = dict(points=points,volume=volume,rgb=rgb)
        solids.append(dict(id=name,rgb=rgb,max_error_pm=0,shape=shape))
    timings = []
    for i in range(3):
        rng.shuffle(edits)
        rng.shuffle(solids)
        job = directory / f"job-{i}.json"
        saved = directory / f"model-{i}.nm.json"
        job.write_text(json.dumps(dict(solids=solids,edits=edits,save=str(saved))))
        before = time.perf_counter_ns()
        result = subprocess.run([binary,job],capture_output=True)
        timings.append(time.perf_counter_ns()-before)
        require(result.returncode == 0,result.stderr.decode())
        check(read(saved),expected)
    for mutate in ("missing", "spike", "reverse", "units", "hole", "material"):
        asset = read(saved)
        first = asset["parts"][0]
        if mutate == "missing":
            asset["parts"].pop()
        elif mutate == "spike":
            first["vertices_nm"][0][0] += 1
        elif mutate == "reverse":
            first["faces"][0].reverse()
        elif mutate == "units":
            asset["format"] = "mm"
        elif mutate == "material":
            first["rgb"][0] ^= 1
        else:
            first["faces"].pop()
        rejected(asset,expected)
    require(digest == sha256(binary.read_bytes()).hexdigest(), "binary changed")
    return dict(seed=seed, binary_sha256=digest, scope="development", cases=72,
                detected_corruptions=6, process_ns=timings, independent_holdout="pending")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--seed",type=int)
    options = parser.parse_args()
    seed = options.seed if options.seed is not None else secrets.randbits(62)
    evidence = run(options.binary.resolve(),options.directory.resolve(),seed)
    (options.directory / "evidence.json").write_text(json.dumps(evidence,indent=2))
    print(json.dumps(evidence))

