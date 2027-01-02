"""Lossless import of RGBE scanlines representable on the Q8.24 grid."""
import argparse
import re
from pathlib import Path
from struct import pack


def plane(stream, width):
    row = bytearray()
    while len(row) < width:
        count, = stream.read(1)
        if count == 0:
            raise ValueError("empty packet")
        if count > 128:
            channel, = stream.read(1)
            row.extend(bytes([channel]) * (count - 128))
        else:
            block = stream.read(count)
            if len(block) != count:
                raise ValueError("truncated packet")
            row.extend(block)
    if len(row) != width:
        raise ValueError("packet crosses scanline")
    return row


def channel(code, exponent):
    if not exponent:
        return 0
    shift = exponent - 112
    word, remainder = divmod(code << max(0, shift), 1 << max(0, -shift))
    if remainder or word >= 1 << 32:
        raise ValueError("not representable exactly as Q8.24")
    return word


def convert(stream):
    if stream.readline() != b"#?RADIANCE\n":
        raise ValueError("expected Radiance signature")
    fields = []
    while (line := stream.readline()) != b"\n":
        if not line:
            raise ValueError("truncated header")
        fields.append(line.strip())
    if b"FORMAT=32-bit_rle_rgbe" not in fields:
        raise ValueError("expected scanline RGBE")
    match = re.fullmatch(rb"-Y (\d+) \+X (\d+)\n", stream.readline())
    if not match:
        raise ValueError("unsupported orientation")
    height, width = map(int, match.groups())
    if not 8 <= width <= 32767 or not 0 < height <= 65535:
        raise ValueError("invalid scanline dimensions")
    output = bytearray(pack("<4sIII", b"MQI1", width, height, 24))
    for _ in range(height):
        if stream.read(4) != pack(">BBH", 2, 2, width):
            raise ValueError("bad scanline header")
        planes = [plane(stream, width) for _ in range(4)]
        for r, g, b, e in zip(*planes, strict=True):
            output.extend(pack("<III", channel(r, e), channel(g, e), channel(b, e)))
    if stream.read(1):
        raise ValueError("trailing source data")
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    with args.source.open("rb") as source:
        result = convert(source)
    with args.destination.open("xb") as out:
        out.write(result)
