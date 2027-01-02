"""Frozen MCP replay. Run from repository root with a fresh output directory."""
import argparse
import ctypes
import hashlib
from fractions import Fraction
import exact_json as json
from pathlib import Path
import shutil
import subprocess
import time

parser = argparse.ArgumentParser()
parser.add_argument("exe", type=Path)
parser.add_argument("fixture", type=Path, help="PNG from alignment single_view_t05")
parser.add_argument("out", type=Path)
parser.add_argument("--compact", action="store_true")
parser.add_argument("--adapter", choices=["hardware", "warp"], default="warp")
args = parser.parse_args()
dest = args.out.resolve()
dest.mkdir(parents=True)
shutil.copyfile(args.fixture, dest / "fixture.png")
job = json.loads(Path("acceptance/single-view.json").read_bytes())
for op in job:
    for obj in (op, op.get("spec", {})):
        if "adapter" in obj:
            obj["adapter"] = args.adapter
    if op["op"] == "freeze_contract":
        op["adapter"] = args.adapter
exe = args.exe.resolve()
child = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=dest)
calls = []
def call(name, params, fail=False):
    req = {"jsonrpc":"2.0", "id":len(calls)+1, "method":"tools/call",
           "params":{"name":name,"arguments":params}}
    wire = (json.dumps(req, separators=(",",":"))+"\n").encode()
    t = time.perf_counter_ns()
    child.stdin.write(wire)
    child.stdin.flush()
    raw = child.stdout.readline()
    elapsed = Fraction(time.perf_counter_ns()-t,1000000)
    response = json.loads(raw)["result"]
    row = dict(request=req, result=response, ms=elapsed, tx=len(wire), rx=len(raw),
               structured_bytes=len(json.dumps(response["structuredContent"],separators=(",",":")).encode()))
    calls.append(row)
    with (dest / "trace.jsonl").open("a", encoding="utf8") as file:
        print(json.dumps(row),file=file)
    result = response["structuredContent"]
    assert response["isError"] == fail, str(result)[:700]
    return result

scene = {"materials":[{"id":"surface","color":[122,89,60]}],
         "bake":{"resolution":256,"seed":137,"ao_samples":1,"ao_radius":Fraction("0.02"),"edge_width":Fraction("0.001")},
         "parts":[{"part_id":"plate","material":"surface","shape":{"type":"box","size":[1,1,1]}}]}
if args.compact:
    call("configure", {"transport":"structured"})
call("new", {"path":"session.json","project":scene})
edit = {"scope":"part","id":"plate","field":"translate","value":[1,2,3]}
changed = call("scene_edit", edit)
call("save", {})
saved = (dest/"session.json").read_bytes()
call("scene_edit", dict(edit,field="shape",value={"type":"box","size":[1,-1,1]}),True)
inspected = call("inspect", {})
assert saved == (dest/"session.json").read_bytes()
call("undo", {})
call("scene_edit", edit)
call("bake", {"args":["--adapter",args.adapter]})
call("export", {"args":["-o","plate.mgb"]})
call("studio", {"commands":job})
times = []
for i in range(23):
    preview = dict(job[10], **{k:f"{i}-{k}.png" for k in ("overlay","heatmap","sheet")})
    call("studio", {"commands":[preview]})
    times.append(calls[-1]["ms"])
# Windows PROCESS_MEMORY_COUNTERS, PeakWorkingSetSize is the first SIZE_T.
mem = (ctypes.c_size_t * 10)()
assert ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(child._handle)),
                                               ctypes.byref(mem),ctypes.sizeof(mem))
child.stdin.close()
assert child.wait() == 0
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
metrics = dict(version=subprocess.check_output([exe,"--version"]).decode().strip(),
               executable=digest(exe), adapter=args.adapter, peak_working_set=mem[1],
               same_report=changed==inspected, calls=len(calls), tx=sum(r["tx"] for r in calls),
               rx=sum(r["rx"] for r in calls), structured_bytes=sum(r["structured_bytes"] for r in calls),
               preview_ms=[sorted(times[3:])[rank-1] for rank in (10,19)],
               hashes={f.name:digest(f) for f in dest.iterdir() if f.suffix in (".png",".mgb")})
(dest / "metrics.json").write_text(json.dumps(metrics,indent=2))
print({k:v for k,v in metrics.items() if k!="hashes"})
