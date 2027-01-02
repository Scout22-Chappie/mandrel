"""Separate CPU curve measurement, PNG output, and audited WARP review."""
import exact_json as json
from fractions import Fraction
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time

exe,image,out=map(lambda s:Path(s).resolve(),sys.argv[1:])
out.mkdir(parents=True)
shutil.copyfile(image,out/"fixture.png")
job=json.loads(Path("acceptance/single-view.json").read_bytes())
p=subprocess.Popen([exe,"mcp"],cwd=out,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
def call(commands):
    wire=json.dumps(dict(jsonrpc="2.0",method="tools/call",id=1,params=dict(name="studio",arguments=dict(commands=commands))))+"\n"
    t=time.perf_counter_ns()
    p.stdin.write(wire.encode())
    p.stdin.flush()
    raw=p.stdout.readline()
    ms=Fraction(time.perf_counter_ns()-t,1000000)
    result=json.loads(raw)["result"]
    if result["isError"]:
        raise RuntimeError(result["structuredContent"])
    return ms
call(job[:6]+[job[7]])
profile={}
for stage in ["compare","overlay","audit","review"]:
    samples=[]
    for i in range(23):
        compare=dict(op="compare",reference="front")
        cmd={"compare":compare,"overlay":dict(compare,overlay=f"edge{i}.png"),
             "audit":job[11],"review":dict(job[10],overlay=f"o{i}.png",heatmap=f"h{i}.png",sheet=f"s{i}.png")}[stage]
        samples.append(call([cmd]))
    profile[stage]=samples
    print(stage,statistics.median(samples[3:]),sorted(samples[3:])[18])
p.stdin.close()
if p.wait()!=0:
    raise RuntimeError("MCP process did not exit cleanly")
(out/"times.json").write_text(json.dumps(profile))
