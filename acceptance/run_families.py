"""Run the fixed development conditions on a previously frozen executable."""
from pathlib import Path
import hashlib,subprocess,sys,time
import exact_json as json
from fractions import Fraction
from collections import Counter
exe,folder=map(lambda p:Path(p).resolve(),sys.argv[1:3])
adapter=sys.argv[3]
assert adapter in ("warp","hardware")
cases=json.loads((folder/"frozen.json").read_bytes())
digest=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
identity=digest(exe)
results=[]
def invoke(d,label,args):
    t=time.perf_counter_ns()
    proc=subprocess.run([exe,*args],cwd=d,capture_output=True)
    elapsed=Fraction(time.perf_counter_ns()-t,1000000000)
    data=proc.stderr if proc.returncode else proc.stdout
    (d/(label+".json")).write_bytes(data)
    value=json.loads(data)
    if proc.returncode:
        return dict(status="failed",error=value["error"],seconds=elapsed)
    return dict(status="passed",seconds=elapsed)
for i,case in enumerate(cases):
    d=folder/case["name"]
    if digest(d/"source.json")!=case["sha256"] or digest(exe)!=identity:
        raise RuntimeError("frozen build or scene changed")
    item=dict(case,build=identity,adapter=adapter)
    item["export"]=invoke(d,"export",["export","source.json","-o","actual.mgb"])
    item["quality"]=invoke(d,"quality",["check","source.json","--geometry-only"])
    if item["export"]["status"]=="passed":
        item["asset"]=digest(d/"actual.mgb")
        views=[("front","shaded"),("right","shaded"),("front","part_id"),("front","depth"),("iso","normal")]
        rows=[["--pass",channel,"--view",view,"--size","320","--adapter",adapter,"-o",f"{view}-{channel}.png"] for view,channel in views]
        (d/"views.json").write_text(json.dumps(rows))
        item["frames"]=invoke(d,"frames",["render-set","source.json","views.json"])
        if item["frames"]["status"]=="passed":
            evidence=json.loads((d/"frames.json").read_bytes())
            if len(evidence)!=len(rows) or any(x["adapter"]["actual"]!=adapter or x["foreground_pixels"]<=0 or x["width"]!=320 or x["height"]!=320 for x in evidence):
                raise RuntimeError("wrong or empty frame")
            if any(x["lighting"]["hdr"]!="procedural_studio" for x in evidence[:2]):
                raise RuntimeError("unexpected lighting")
            item["images"]={r[-1]:digest(d/r[-1]) for r in rows}
            (d/"trace.json").write_text(json.dumps([dict(op="analyze_reference",id="original",image="front-shaded.png")]))
            item["analysis"]=invoke(d,"analysis",["studio","trace.json"])
    results.append(item)
    (folder/"results.json").write_text(json.dumps(results,indent=2))
    print(i+1,case["name"],[(k,item[k]["status"]) for k in ("export","quality","frames","analysis") if k in item],flush=True)
for k in ("export","quality","frames","analysis"):
    print(k,Counter(x.get(k,{}).get("status","not_run") for x in results))
