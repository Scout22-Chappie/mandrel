"""Inject corruption into private in-memory copies of a dense MGB file."""
import argparse
import json
from pathlib import Path
import struct
from mgb_oracle import Asset, FIXED, WIDTH


def exercise(source):
    original = Asset(source)
    baseline = original.audit()
    header_size = struct.unpack_from("<I", source, 12)[0]
    doc = json.loads(source[20:20+header_size])
    binary = source[28+header_size:]
    prim = doc["meshes"][0]["primitives"][0]
    position = doc["accessors"][prim["attributes"]["POSITION"]]
    indices = doc["accessors"][prim["indices"]]

    def offset(a):
        return a.get("byteOffset", 0) + doc["bufferViews"][a["bufferView"]].get("byteOffset", 0)

    def assemble(payload):
        header = json.dumps(doc, separators=(",", ":")).encode("utf-8")
        header += b" " * (-len(header) % 4)
        return (source[:8] + struct.pack("<II4s", 28+len(header)+len(payload), len(header), b"JSON")
                + header + struct.pack("<I4s", len(payload), b"BIN\0") + payload)

    detected = []

    def must_reject(label, data):
        try:
            Asset(data).audit()
        except ValueError:
            detected.append(label)
        else:
            raise AssertionError(f"accepted {label}")

    Asset(assemble(binary)).audit()
    must_reject("truncation", source[:-1])
    must_reject("foreign magic", b"glTF"+source[4:])
    if position["componentType"] != FIXED:
        raise ValueError("expected native positions")
    position["componentType"] = 5126
    must_reject("foreign component", assemble(binary))
    position["componentType"] = FIXED
    position["count"] += 1
    must_reject("invalid range", assemble(binary))
    position["count"] -= 1
    at = offset(position)
    must_reject("undefined coordinate", assemble(binary[:at]+bytes(31)+b"\x80"+binary[at+32:]))
    extreme = ((1 << 255)-1).to_bytes(32, "little")
    must_reject("stale bounds", assemble(binary[:at]+extreme+binary[at+32:]))
    at = offset(indices)
    width = WIDTH[indices["componentType"]]
    must_reject("duplicated corner", assemble(binary[:at]+binary[at+width:at+2*width]+binary[at+width:]))
    if Asset(source).audit() != baseline:
        raise AssertionError("baseline changed")
    return {"asset": baseline, "detected": detected}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("asset", type=Path)
    print(json.dumps(exercise(parser.parse_args().asset.read_bytes())))

