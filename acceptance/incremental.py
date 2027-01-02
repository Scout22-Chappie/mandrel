"""Measure real release edits in a new, private workspace. No cargo clean."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def hash_file(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def objects(release):
    # Check file identity and mtime too. LLVM can emit identical bytes again.
    records = {}
    for pattern in ("*.o", "*.pre-lto.bc"):
        for path in (release / "incremental").glob("mandrel-*/s-*/" + pattern):
            st = path.stat()
            records[path.name] = [st.st_ino, st.st_mtime_ns, hash_file(path)]
    return records


def measure(before, after, suffix):
    files = [name for name in after if name.endswith(suffix)]
    return dict(total=len(files), rewritten=sum(before.get(n) != after[n] for n in files),
                changed=sum(n not in before or before[n][-1] != after[n][-1] for n in files))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--source", type=Path, default=Path("."))
    parser.add_argument("--rounds", type=int, default=1)
    args = parser.parse_args()
    require(args.rounds > 0, "expected positive rounds")
    out = args.out.resolve()
    out.mkdir(parents=True)
    src = args.source.resolve()
    work = out / "work"
    work.mkdir()
    for name in ("src", "vendor", "assets", ".agents/skills/mandrel", ".cargo", "tests/exact"):
        shutil.copytree(src / name, work / name)
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(src / name, work / name)
    release = work / "target/release"
    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target"))
    app = release / "mandrel.exe"
    guide = work / ".agents/skills/mandrel/SKILL.md"
    (work / "part.json").write_text(json.dumps({
        "materials": [{"id": "m", "color": [31, 52, 86]}],
        "parts": [{"part_id": "hub", "material": "m",
                   "shape": {"type": "cylinder", "radius": 1, "height": 2, "segments": 32}}]
    }))
    results = []
    expected = None

    def run(*cmd, stdin=None):
        return subprocess.run(cmd, cwd=work, env=env, input=stdin, stdout=subprocess.PIPE,
                              check=True).stdout

    def build(case):
        nonlocal expected
        before = objects(release)
        log = out / f"{len(results):02}-{case}.log"
        with log.open("wb") as stream:
            start = time.perf_counter_ns()
            subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "mandrel", "-v"],
                           cwd=work, env=env, stderr=stream, check=True)
            elapsed = time.perf_counter_ns() - start
        after = objects(release)
        info = dict(case=case, ns=elapsed, obj=measure(before, after, ".o"),
                    ir=measure(before, after, ".pre-lto.bc"), binary=hash_file(app))
        if case != "initial":
            require(info["obj"]["total"], "missing rustc incremental objects")
        text = guide.read_bytes()
        require(run(app, "skills") == text, "stale CLI guide")
        request = dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name="skills", arguments={}))
        reply = json.loads(run(app, "mcp", stdin=json.dumps(request).encode()+b"\n"))["result"]
        require(reply["structuredContent"]["markdown"].encode() == text, "stale MCP guide")
        require(reply["content"][0]["text"].encode() == text, "stale MCP text transport")
        report = run(app, "inspect", "part.json")
        if expected is None:
            expected = report
        require(report == expected, "geometry changed")
        info["inspection"] = hashlib.sha256(report).hexdigest()
        results.append(info)
        print(json.dumps(info), flush=True)
        (out / "results.json").write_text(json.dumps(results, indent=2))

    (out / "rustc.txt").write_bytes(run("rustc", "-vV"))
    build("initial")
    build("noop")
    probes = [
        ("guide", guide, b"", b"\nIncremental build probe.\n"),
        ("parser", work / "src/cli.rs", b"unknown command '", b"unrecognized command '"),
        ("mesh", work / "src/mesh.rs", b"if ratio > aspect {", b"if aspect < ratio {"),
        ("fixed", work / "src/fixed.rs", b"if self == ZERO || b == ZERO {",
         b"if b == ZERO || self == ZERO {"),
    ]
    # These are fixture inputs. An edit is made only after the previous
    # synchronous Cargo process, CLI and stdio session have all exited.
    for i in range(args.rounds):
        for case, path, a, b in probes:
            data = path.read_bytes()
            if i % 2:
                a, b = b, a
            if a:
                require(data.count(a) == 1, f"ambiguous edit in {path}")
                data = data.replace(a, b)
            else:
                data += b
            path.write_bytes(data)
            build(case)
            if case == "parser":
                p = subprocess.run([app, "unknown"], cwd=work, capture_output=True)
                require(p.returncode and b in p.stderr, "stale parser")
    build("noop")


if __name__ == "__main__":
    main()
