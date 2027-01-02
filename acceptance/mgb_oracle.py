"""Independent dense MGB audit for exported mesh and animation data.
All checks operate on file bytes. No production code or prior reports used.
"""
import argparse
from fractions import Fraction
from hashlib import sha256
import json
from pathlib import Path
from struct import unpack_from

SCALE = 1 << 128
FIXED = 0x4D51
WIDTH = {5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, FIXED: 32}
COUNT = dict(SCALAR=1, VEC2=2, VEC3=3, VEC4=4, MAT4=16)


def require(condition, name):
    if not condition:
        raise ValueError(name)


def reject(token):
    raise ValueError(f"invalid numeric token {token}")


def unique(pairs):
    fields = dict(pairs)
    require(len(fields) == len(pairs), "duplicate key")
    if "$q128" not in fields:
        return fields
    n = int(fields["$q128"])
    require(len(fields) == 1 and str(n) == fields["$q128"], "noncanonical Q field")
    require(abs(n) < 1 << 255, "Q field out of range")
    return Fraction(n, SCALE)


def index(n):
    require(type(n) is int and 0 <= n < 1 << 32, "expected unsigned index")
    return n


class Asset:
    def __init__(self, data):
        self.sha = sha256(data).hexdigest()
        magic, version, size, h, label = unpack_from("<4sIII4s", data)
        require((magic, version, size, label) == (b"MGB\0", 1, len(data), b"JSON"), "header")
        require(h % 4 == 0 and h + 28 <= size, "header extent")
        d = self.doc = json.loads(data[20:20+h], object_pairs_hook=unique,
                                  parse_float=reject, parse_constant=reject)
        require(d["asset"]["format"] == "mandrel-binary-1", "format")
        length, label = unpack_from("<I4s", data, 20+h)
        require(label == b"BIN\0" and 28+h+length == size and length % 4 == 0, "payload")
        require(len(d["buffers"]) == 1 and "uri" not in d["buffers"][0], "embedded buffer")
        n = index(d["buffers"][0]["byteLength"])
        require(n <= length < n+4, "payload extent")
        self.payload = memoryview(data)[28+h:28+h+n]
        for v in d["bufferViews"]:
            offset = index(v.get("byteOffset", 0))
            require(index(v["buffer"]) == 0 and offset+index(v["byteLength"]) <= n, "view")
        for i, stream in enumerate(d["accessors"]):
            lo = hi = None
            for row in self.rows(i):
                if lo is None:
                    lo, hi = list(row), list(row)
                else:
                    for k, x in enumerate(row):
                        lo[k] = min(lo[k], x)
                        hi[k] = max(hi[k], x)
            for k, bound in (("min", lo), ("max", hi)):
                if k in stream:
                    require(stream[k] == bound, f"stream {i} incorrect {k}")

    def rows(self, i):
        a = self.doc["accessors"][index(i)]
        v = self.doc["bufferViews"][index(a["bufferView"])]
        code = index(a["componentType"])
        require(code in WIDTH and "sparse" not in a, "unknown or sparse stream")
        require(not a.get("normalized") or code in (5120, 5121, 5122, 5123), "normalized")
        unit = WIDTH[code]
        width = unit * COUNT[a["type"]]
        stride = index(v.get("byteStride", width))
        start = index(v.get("byteOffset", 0))
        off = index(a.get("byteOffset", 0))
        count = index(a["count"])
        require(count and width <= stride and stride % unit == 0, "stride or count")
        require(off+(count-1)*stride+width <= v["byteLength"], "accessor extent")
        for j in range(count):
            row = []
            p = start+off+j*stride
            for k in range(p, p+width, unit):
                x = int.from_bytes(self.payload[k:k+unit], "little", signed=code in (5120, 5122, FIXED))
                if code == FIXED:
                    require(x != -(1 << 255), "reserved code")
                    x = Fraction(x, SCALE)
                row.append(x)
            yield tuple(row)

    def audit(self):
        d = self.doc
        primitives = vertices = triangles = 0
        for mesh in d["meshes"]:
            for primitive in mesh["primitives"]:
                require(primitive.get("mode", 4) == 4, "triangle topology")
                attrs = primitive["attributes"]
                stream = d["accessors"][index(attrs["POSITION"])]
                require(stream["type"] == "VEC3" and stream["componentType"] == FIXED, "position")
                n = stream["count"]
                for block in [attrs, *primitive.get("targets", [])]:
                    for ref in block.values():
                        require(d["accessors"][index(ref)]["count"] == n, "vertex count")
                ids = [index(i) for i, in self.rows(primitive["indices"])]
                require(len(ids) % 3 == 0 and max(ids) < n, "index range")
                for k in range(0, len(ids), 3):
                    require(len(set(ids[k:k+3])) == 3, "repeated index")
                if "WEIGHTS_0" in attrs:
                    a = d["accessors"][attrs["WEIGHTS_0"]]
                    require(a["normalized"] and a["componentType"] == 5123, "weight format")
                    for row in self.rows(attrs["WEIGHTS_0"]):
                        require(sum(row) == 65535, "weight sum")
                primitives += 1
                vertices += n
                triangles += len(ids)//3
        require(primitives > 0, "missing mesh")
        for skin in d.get("skins", []):
            a = d["accessors"][index(skin["inverseBindMatrices"])]
            require(a["type"] == "MAT4" and a["count"] == len(skin["joints"]) and
                    a["componentType"] == FIXED, "inverse bind layout")
        for anim in d.get("animations", []):
            for channel in anim["channels"]:
                sampler = anim["samplers"][index(channel["sampler"])]
                times = [t for t, in self.rows(sampler["input"])]
                require(times[0] >= 0 and all(a < b for a, b in zip(times, times[1:])), "sample time")
                a = d["accessors"][index(sampler["output"])]
                require(a["componentType"] == FIXED and a["count"] % len(times) == 0, "keyframes")
        return dict(sha256=self.sha, primitives=primitives, vertices=vertices, triangles=triangles,
                    streams=len(d["accessors"]), scope="dense export layout, extrema, indices and weights",
                    independent_holdout="pending")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("asset", type=Path)
    args = parser.parse_args()
    print(json.dumps(Asset(args.asset.read_bytes()).audit()))

