"""Offline o200k_base count for the structured JSON recorded by paired.py.

Requires tiktoken. Only the vocabulary is loaded by the tokenizer. No
trace, model, project path or user message is submitted for inference.
"""
import argparse
from hashlib import sha256
from pathlib import Path

import tiktoken
import exact_json as json
from mgb_oracle import Asset, require
from prism_oracle import evaluate


def read(folder, encoding):
    metrics = json.loads((folder/"metrics.json").read_bytes())
    rows = [json.loads(r) for r in (folder/"trace.jsonl").read_bytes().splitlines()]
    require(len(rows) == metrics["calls"] > 0, "trace length")
    outputs = [json.dumps(r["result"]["structuredContent"], separators=(",", ":")) for r in rows]
    for row, content in zip(rows, outputs, strict=True):
        require(len(content.encode()) == row["structured_bytes"], "serialized byte count")
    require(sum(row["structured_bytes"] for row in rows) == metrics["structured_bytes"], "total bytes")
    digests = {p.name: sha256(p.read_bytes()).hexdigest() for p in folder.iterdir()
               if p.suffix in (".mgb", ".png")}
    require(digests == metrics["hashes"], "delivered bytes")
    for file in ("plate.mgb", "verified.mgb"):
        Asset((folder/file).read_bytes()).audit()
    require(evaluate(folder/"expected.json", folder/"verified.mgb")["status"] == "pass", "projection")
    counts = [len(encoding.encode_ordinary(text)) for text in outputs]
    return rows, digests, dict(calls=len(rows), structured_tokens=sum(counts), per_call=counts,
                               preview_ms=metrics["preview_ms"], executable=metrics["executable"])


def compare(exe, full, compact):
    enc = tiktoken.get_encoding("o200k_base")
    a, x, first = read(full, enc)
    b, y, second = read(compact, enc)
    require(first["executable"] == second["executable"] == sha256(exe.read_bytes()).hexdigest(), "build")
    require(x == y, "asset and image hashes")
    require((full/"session.json").read_bytes() == (compact/"session.json").read_bytes(), "session bytes")
    require(b[0]["request"]["params"]["name"] == "configure", "compact setup")
    for left, right in zip(a, b[1:], strict=True):
        require(left["request"]["params"] == right["request"]["params"], "task sequence")
        require(left["result"]["isError"] == right["result"]["isError"], "failure mask")
    return dict(encoding=enc.name, tokenizer=tiktoken.__version__, matching_outputs=len(x),
                full=first, compact=second, scope="serialized structuredContent only",
                independent_holdout="pending")


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("root", type=Path)
    directory = args.parse_args().root
    print(json.dumps(compare(directory/"mandrel.exe", directory/"full", directory/"compact")))
