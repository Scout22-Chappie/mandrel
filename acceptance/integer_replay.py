"""Differential replay of a single frozen job through CLI, standalone and MCP."""
from pathlib import Path
import hashlib
import json
import random
import subprocess
import sys
import time

standalone,main,root=map(lambda s:Path(s).resolve(),sys.argv[1:4])
seed=int(sys.argv[4])
rng=random.Random(seed)
root.mkdir(parents=True)
digest=lambda file:hashlib.sha256(file.read_bytes()).hexdigest()
inputs={}
cases=[]
def require(ok,s):
    if not ok:
        raise ValueError(s)

def case(cmd,obj,expected):
    name=f"input-{len(cases)}.json"
    (root/name).write_text(json.dumps(obj))
    inputs[name]=digest(root/name)
    cases.append((cmd,name,expected))

def ring(points):
    return list(zip(points,points[1:]+points[:1]))

for i in range(6):
    # A concave orthogonal profile with exact area, random offset and unit scale.
    w,h=rng.randrange(40,1300),rng.randrange(30,800)
    right,low=rng.randrange(1,w),rng.randrange(1,h)
    x,y=rng.randrange(-10**18,10**18),rng.randrange(-10**18,10**18)
    step=rng.randrange(10,1000000)
    height=rng.randrange(1,10000)
    points=[[0,0],[w,0],[w,low],[right,low],[right,h],[0,h]]
    outline=[[x+a*step,y+b*step] for a,b in points]
    name=f"body {i}e3"
    spec=dict(id=name,ring_nm=outline[::-1] if i%2 else outline,z_nm=[-height,0],rgb=[29,39,91])
    path=f"mesh-{i}.nm.json"
    job=dict(extrude=[spec],save=path)
    (root/f"recipe-{i}.json").write_text(json.dumps(job))
    inputs[f"recipe-{i}.json"]=digest(root/f"recipe-{i}.json")
    report=json.loads(subprocess.check_output([standalone,f"recipe-{i}.json"],cwd=root))
    volume=(w*low+right*(h-low))*step*step*height
    require(report["parts"][0]["signed_volume_times_six_nm3"]==str(volume*6),"volume")
    inputs[path]=digest(root/path)
    case("asset",dict(source=path),None)
    lines=ring([[a*1000,b*1000] for a,b in points])
    for dx,outcome in [(0,None),(500,None),(501,"curve_limit_exceeded")]:
        ref=[[[a+dx,b] for a,b in seg] for seg in lines]
        case("outline",dict(source=path,origin_nm=[x,y],step_nm=step,units_per_px=1000,limit_units=500,
                            parts=[dict(part_id=name,reference=ref)]),outcome)
        case("curves",dict(units_per_px=1000,limit_units=500,reference=ref,candidate=lines),outcome)
    case("outline",dict(source=path,origin_nm=[x,y],step_nm=step,units_per_px=1000,limit_units=500,parts=[]),"part_set_mismatch")

frozen=dict(main=digest(main),standalone=digest(standalone),inputs=inputs,seed=seed)
(root/"frozen.json").write_text(json.dumps(frozen,indent=2))
def cli(argv):
    r=subprocess.run(argv,cwd=root,capture_output=True)
    require(r.returncode in (0,1),r.stderr[:180])
    return json.loads(r.stdout if not r.returncode else r.stderr)

proc=subprocess.Popen([main,"mcp"],cwd=root,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
def rpc(method,params):
    payload=dict(jsonrpc="2.0",id=1,method=method,params=params)
    proc.stdin.write((json.dumps(payload)+"\n").encode())
    proc.stdin.flush()
    return json.loads(proc.stdout.readline())["result"]
def call(cmd,name):
    r=rpc("tools/call",dict(name="integer_"+cmd,arguments=dict(path=name)))
    v=r["structuredContent"]
    require(r["isError"]==("error" in v),"MCP status")
    return v

outputs=[]
try:
    tools={x["name"] for x in rpc("tools/list",{})["tools"]}
    require({"integer_curves","integer_asset","integer_outline"}<=tools,"missing MCP tool")
    for cmd,name,expected in cases:
        args=[name] if cmd=="asset" else [cmd,name]
        a=cli([standalone,*args])
        b=cli([main,"integer",*args])
        c=call(cmd,name)
        require(a==b==c,(cmd,name,str(a)[:196],str(b)[:196],str(c)[:196]))
        require(a.get("error",{}).get("code")==expected,(name,expected,str(a)[:196]))
        outputs.append(dict(input=name,operation=cmd,actual=a))
    times=[]
    cmd,name,_=cases[1]
    for _ in range(23):
        start=time.perf_counter_ns()
        result=call(cmd,name)
        times.append(time.perf_counter_ns()-start)
        require(result==outputs[1]["actual"],"unstable repeated response")
finally:
    proc.stdin.close()
    proc.wait(timeout=15)
require(digest(main)==frozen["main"] and digest(standalone)==frozen["standalone"],"changed binary")
require(all(digest(root/name)==value for name,value in inputs.items()),"changed input")
summary=dict(total=len(outputs),correct_completion=sum(c[-1] is None for c in cases),
             correct_rejection=sum(c[-1] is not None for c in cases),warmup_ns=times[:3],
             elapsed_ns=times[3:],p50_ns=sorted(times[3:])[9],p95_ns=sorted(times[3:])[18],
             external_holdout="pending")
(root/"results.json").write_text(json.dumps(dict(summary=summary,cases=outputs),indent=2))
print(json.dumps(summary))
