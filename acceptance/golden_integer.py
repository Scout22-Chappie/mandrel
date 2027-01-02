"""Compare a native delivery against a read-only historical binary baseline.
No geometry generation, no previous report, and no binary real arithmetic.
The old significant-bit grid is used only to check the old file's raw words.
"""
from fractions import Fraction
from pathlib import Path
import json
import sys
from struct import unpack_from

from mgb_oracle import Asset, FIXED, SCALE, require, unique, reject


def legacy_word(n, d):
    if not n:
        return 0
    sign = int(n < 0) << 31
    n = abs(n)
    exponent = n.bit_length() - d.bit_length()
    if n << max(0, -exponent) < d << max(0, exponent):
        exponent -= 1
    exponent = max(-126, exponent)
    step = 23 - exponent
    divisor = d << max(0, -step)
    m, rem = divmod(n << max(0, step), divisor)
    m += int(rem * 2 > divisor or (rem * 2 == divisor and m & 1))
    value = ((exponent + 126) << 23) + m
    require(0 <= value < 255 << 23, "unrepresentable reference")
    return sign | value


def compare_tree(a, b, path):
    if isinstance(a, dict):
        require(isinstance(b, dict) and a.keys() == b.keys(), path)
        for k in a:
            compare_tree(a[k], b[k], f"{path}.{k}")
    elif isinstance(a, list):
        require(isinstance(b, list) and len(a) == len(b), path)
        for i, (x, y) in enumerate(zip(a, b, strict=True)):
            compare_tree(x, y, f"{path}[{i}]")
    elif isinstance(b, Fraction):
        require(type(a) in (Fraction, int), path)
        if path.startswith("root.accessors[") and (".max[" in path or ".min[" in path):
            require(legacy_word(a.numerator, a.denominator) == legacy_word(b.numerator, b.denominator), path)
        else:
            require(round(a * SCALE) == b * SCALE, path)
    else:
        require(a == b and (type(a) is type(b) or type(a) is Fraction and type(b) is int), path)


def compare(old_path, new_path):
    baseline = old_path.read_bytes()
    asset = Asset(new_path.read_bytes())
    asset.audit()
    magic, version, size, n, tag = unpack_from("<4sIII4s", baseline)
    require((magic, version, size, tag) == (b"glTF", 2, len(baseline), b"JSON") and n % 4 == 0, "historical header")
    old = json.loads(baseline[20:20+n], object_pairs_hook=unique, parse_float=Fraction, parse_constant=reject)
    length, tag = unpack_from("<I4s", baseline, 20+n)
    raw = memoryview(baseline)[28+n:]
    require(tag == b"BIN\0" and len(raw) == length and length % 4 == 0, "historical payload")
    new = asset.doc
    require(new["asset"].pop("format") == "mandrel-binary-1", "format")
    require(old["buffers"][0].pop("byteLength") == len(raw), "historical size")
    require(new["buffers"][0].pop("byteLength") == len(asset.payload), "native size")
    wide = set()
    narrow = set()
    for a, b in zip(old["accessors"], new["accessors"], strict=True):
        if a["componentType"] == 5126:
            require(b["componentType"] == FIXED, "continuous component")
            wide.add(a["bufferView"])
            a["componentType"] = FIXED
            if "byteOffset" in a:
                a["byteOffset"] *= 8
        else:
            narrow.add(a["bufferView"])
    require(not wide.intersection(narrow), "mixed component view needs independent layout proof")
    p = q = 0
    for i, (a, b) in enumerate(zip(old["bufferViews"], new["bufferViews"], strict=True)):
        left, right = a.pop("byteOffset", 0), b.pop("byteOffset", 0)
        require(left >= p and right >= q and raw[p:left] == asset.payload[q:right], f"padding {i}")
        p, q = left + a.pop("byteLength"), right + b.pop("byteLength")
        require(p <= len(raw) and q <= len(asset.payload), "view bounds")
        if i in wide:
            require(p-left == (q-right)//8 and (q-right)%32 == 0, "expanded component width")
            if "byteStride" in a:
                a["byteStride"] *= 8
            for k in range(left, p, 4):
                j = right + (k-left)*8
                x = int.from_bytes(asset.payload[j:j+32], "little", signed=True)
                require(legacy_word(x, SCALE) == unpack_from("<I", raw, k)[0], f"view {i} offset {k-left}")
        else:
            require(raw[left:p] == asset.payload[right:q], f"integer or image view {i}")
    require(raw[p:] == asset.payload[q:], "tail")
    compare_tree(old, new, "root")


if __name__ == "__main__":
    compare(Path(sys.argv[1]), Path(sys.argv[2]))
    print("all historical streams and metadata checked")
