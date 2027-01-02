"""Replay the frozen interactive and workspace scenarios with exact JSON numbers."""
import argparse
import ctypes
from fractions import Fraction as F
from pathlib import Path
import shutil
import subprocess
import time
from uuid import uuid4

import exact_json as wire
from mgb_oracle import require
from ordered_prism import measure
from replay_audit import audit_all

BASE = ("t05","perspective","hole","local","trace","manual","resume","mcp")
WORKSPACE = ("parent","arc","param","joint","truth","ordered","mode0","mode1","mode2",
             "permutation","seams","needle","anchor-step","backtrack","varied-12071",
             "varied-41011","varied-65521","assembly-9173","assembly-11699","assembly-44267")


def write(path, obj):
    path.write_text(wire.dumps(obj, indent=2), encoding="utf8")


def load(path):
    return wire.loads(path.read_bytes())


def fixture(case, filename):
    paths = [p/filename for p in Path("target").glob("alignment-"+case+"-*-*") if (p/filename).is_file()]
    require(paths, f"missing {case} input {filename}")
    return max(paths, key=lambda p: p.parent.stat().st_mtime_ns)


def job(adapter):
    steps = load(Path(__file__).with_name("single-view.json"))
    steps[7]["adapter"] = adapter
    steps[9]["spec"]["adapter"] = adapter
    steps[10].update(adapter=adapter, zoom="zoom.png")
    return steps


def invoke(exe, folder, name, commands):
    write(folder/(name+".json"), commands)
    result, error = (folder/(name+suffix) for suffix in (".results.json",".stderr.txt"))
    with result.open("wb") as output, error.open("wb") as diagnostics:
        start = time.perf_counter_ns()
        with subprocess.Popen([exe,"studio",name+".json"], cwd=folder, stdout=output, stderr=diagnostics,
                              creationflags=subprocess.CREATE_NO_WINDOW) as p:
            mem = (ctypes.c_size_t * 10)()
            require(ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(p._handle)),
                    ctypes.byref(mem), ctypes.sizeof(mem)), "process memory")
            code = p.wait()
            require(ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(p._handle)),
                    ctypes.byref(mem), ctypes.sizeof(mem)), "peak memory")
            elapsed = time.perf_counter_ns()-start
    require(code == 0, f"{name}: {error.read_bytes()[:1000]!r}")
    write(folder/(name+".cost.json"), dict(wall_ms=F(elapsed,1000000), sampled_parent_peak_bytes=mem[1]))
    return load(result)["results"]


def mcp(exe, folder, steps):
    calls = []
    for i, batch in enumerate((steps[:6],steps[6:10],steps[10:]), 1):
        req = dict(jsonrpc="2.0", id=i, method="tools/call",
                   params=dict(name="studio", arguments=dict(commands=batch)))
        calls.append(wire.dumps(req, separators=(",",":"))+"\n")
    request = "".join(calls).encode()
    (folder/"calls.jsonl").write_bytes(request)
    raw = subprocess.check_output([exe, "mcp"], cwd=folder, input=request)
    (folder/"responses.jsonl").write_bytes(raw)
    replies = [wire.loads(line)["result"] for line in raw.splitlines()]
    require(len(replies)==3 and all(not r["isError"] for r in replies), "MCP batch failed")
    return [step for r in replies for step in r["structuredContent"]["results"]]


def review(exe, folder, adapter, steps, solve_index, baseline=None):
    case = folder.name
    results = mcp(exe, folder, steps) if case == "mcp" else invoke(exe,folder,"job",steps)
    last = steps[-1]
    out = subprocess.check_output([exe,"studio","verify_artifact",last["contract"],last["path"],last["report"]],
                                  cwd=folder)
    (folder/"reread.json").write_bytes(out)
    require(results[-1]["verified"], "unverified delivery")
    data = results[-1]["reload"]
    frame = data["render"]
    require(frame["raster"]["mismatches"] == 0 and data["max_upper_px"] <= F(1,2)
            and frame["adapter"]["requested"] == frame["adapter"]["actual"] == adapter
            and frame["adapter"]["name"].strip(), f"invalid evidence in {case}")
    if case == "truth":
        require(data["model_to_image"] == "fail", "expected distinct image-edge failure")
    iterations = results[solve_index]["iterations"] if solve_index is not None else []
    write(folder/"iterations.json", iterations)
    if baseline is None:
        baseline = results[solve_index]["before"]
        final = results[solve_index]["after"]["max_upper_px"]
        if case not in ("perspective","hole"):
            (folder/"oracle.json").write_text(wire.dumps(measure(folder),default=str),encoding="utf8")
        camera = dict(job(adapter)[1]["camera"], yaw_deg=55, pitch_deg=18)
        invoke(exe,folder,"side",[dict(op="open",path=last["path"]),dict(op="review",spec=dict(
            camera=camera, keys=[job(adapter)[5]["key"]],adapter=adapter,size=[320,240],sheet="side.png"))])
        size = [320,240]
        faces = data["solids"][0]["triangles"]
    else:
        final = results[-1]["before_save"]["max_upper_px"]
        size = load(folder/last["contract"])["view"]["image"]["size"]
        faces = sum(s["triangles"] for s in data["solids"])
    return dict(case=case,adapter=frame["adapter"],size=size,faces=faces,curves=len(data["curves"]),
                steps=len(iterations),initial=[baseline["max_lower_px"],baseline["max_upper_px"]],
                final=final,reload=data["max_upper_px"],worst=data["worst_id"],coverage=frame["coverage"],
                status=results[-1]["alignment_status"],image=data.get("model_to_image"))


def redlines():
    return dict(op="redline_query",path="lines.json",svg="lines.svg",overlay="lines.png")


def first_group(exe, folder, adapter, source):
    case = folder.name
    shutil.copyfile(source,folder/"fixture.png")
    a = job(adapter)
    prefix = a[:7]
    if case == "perspective":
        a[1]["camera"].update(lens=dict(kind="perspective",distance_mm=320,focal_px=640),
                              principal_px=[F(573,4),F(905,8)])
        a[9]["spec"]["max_step_px"] = 1
    if case == "hole":
        a[2]["points_px"] = [[40,40],[280,40],[280,120],[200,120],[200,200],[40,200]]
        a[3]["ids"] = ["body.outer","inner"]
        a[4]["holes"] = ["inner"]
        a[5]["vertices"] = list(range(20))
        a[10].update(supersample=4,tile_px=512)
        prefix = a[:3]+[dict(op="redline_draw",id="inner",reference="front",role="hole",part="body",closed=True,
                          required=True,points_px=[[75,70],[99,70],[99,90],[75,90]])]+a[3:7]
    if case == "local":
        pos = {"0":[F(-463,8),F(147,4),6],"4":[F(-463,8),F(147,4),-6],
               "2":[F(497,8),F(-137,8),6],"6":[F(497,8),F(-137,8),-6]}
        invoke(exe,folder,"seed",a[:6]+[dict(op="set_positions",world_mm=pos),dict(op="save",path="offset.mgb")])
        prefix = [dict(op="open",path="offset.mgb")]+a[:4]+[
            dict(op="bind_curve",id="body.outer",key=a[5]["key"],vertices=[0,1,2,3],back=[4,5,6,7],thickness_mm=12),
            dict(op="region",key=a[5]["key"],vertices=[0,2,4,6],lock_boundary=False)]
    if case == "trace":
        a[2].update(op="redline_trace",search_px=8,points_px=[[49,47],[F(519,2),47],[281,F(619,4)],[65,189]])
    if case == "manual":
        a[2]["points_px"][0][0]=47
        prefix=a[:4]+[dict(op="redline_unlock",ids=["body.outer"]),
             dict(op="redline_edit",id="body.outer",edit=dict(kind="set",index=0,point=[F(193,4),F(93,2)]))]+a[3:7]
    invoke(exe,folder,"initial",prefix+[redlines(),dict(op="review",spec=dict(camera=a[1]["camera"],
            keys=[a[5]["key"]],adapter=adapter,size=[320,240],sheet="initial.png")),dict(op="save",path="initial.mgb")])
    steps=prefix+a[7:13]
    if case == "resume":
        invoke(exe,folder,"checkpoint",prefix+[dict(op="checkpoint",name="shifted"),dict(op="session_save",path="draft.json")])
        recover=[dict(op="session_load",path="draft.json"),dict(op="undo",name="shifted")]
        fail=recover+a[7:10]
        fail[-1]["spec"].update(max_iterations=1,max_step_px=1)
        write(folder/"failure.json",fail)
        proc=subprocess.run([exe,"studio","failure.json"],cwd=folder,capture_output=True)
        (folder/"failure.stderr.txt").write_bytes(proc.stderr)
        require(proc.returncode and not (folder/"expected.json").exists() and
                wire.loads(proc.stderr)["error"]["code"]=="alignment_budget_exhausted","budget rollback")
        steps=recover+job(adapter)[7:13]
        steps[3]["overlay"]="resumed.png"
    return review(exe,folder,adapter,steps,-4)


def workspace(exe, folder, adapter):
    source = fixture(folder.name, "verified-task.json")
    steps = []
    reviewed = False
    freeze = solve = None
    for command in load(source):
        op = command["op"]
        if op in ("reference_open","native_open","open","image_evidence"):
            name = command["image" if op == "reference_open" else "path"]
            require(Path(name).name == name, "expected local fixture")
            shutil.copyfile(source.parent/name,folder/name)
        if op == "freeze_contract":
            command["adapter"] = adapter
            freeze = len(steps)
            save = (dict(op="native_save",path="initial-model.json") if folder.name=="param"
                    else dict(op="save",path="initial.mgb"))
            prefix = steps+[redlines(),save]
        if op == "align_until":
            command["spec"]["adapter"] = adapter
            solve = len(steps)
        if op == "review_overlay":
            command.update(adapter=adapter,zoom="zoom.png")
            reviewed = True
        if op == "save_verified" and not reviewed:
            steps.append(dict(op="review_overlay",reference="front",adapter=adapter,
                              overlay="after.png",heatmap="errors.png",sheet="clay.png",zoom="zoom.png"))
        steps.append(command)
    require(freeze is not None, "missing contract")
    invoke(exe,folder,"initial",prefix)
    setup=steps[:freeze]+[dict(steps[freeze],path="initial-contract.json"),
                          dict(op="compare",reference="front",overlay="baseline.png")]
    before=invoke(exe,folder,"baseline",setup)[-1]
    return review(exe,folder,adapter,steps,solve,before)


if __name__ == "__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("exe",type=Path)
    parser.add_argument("adapter",choices=("hardware",))
    parser.add_argument("image",type=Path,nargs="?")
    args=parser.parse_args()
    binary=args.exe.resolve(strict=True)
    image=args.image or fixture("t05","fixture.png")
    hole=fixture("hole","fixture.png")
    root=Path("target")/f"review-{args.adapter}-{uuid4().hex}"
    root.mkdir()
    print(root,flush=True)
    summary=[]
    for case in BASE+WORKSPACE:
        folder=root/case
        folder.mkdir()
        row=(first_group(binary,folder,args.adapter,hole if case=="hole" else image)
             if case in BASE else workspace(binary,folder,args.adapter))
        summary.append(row)
        print(case, row["steps"], row["initial"], row["final"], row["reload"], row["worst"], row["status"],flush=True)
    write(root/"summary.json",summary)
    audits=audit_all(root)
    require(len(audits)==len(BASE+WORKSPACE), "missing reviewed scenarios")
    (root/"audit.json").write_text(wire.dumps(audits,default=str,indent=2),encoding="utf8")

