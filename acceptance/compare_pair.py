"""Compare three independently recorded runs, including actual output bytes."""
from pathlib import Path
from fractions import Fraction
import exact_json as json
import struct
import sys

def glb(path):
    raw=path.read_bytes()
    n=struct.unpack_from("<I",raw,12)[0]
    doc=json.loads(raw[20:20+n])
    name=doc["asset"].pop("generator")
    return name,doc,raw[20+n:]

def load(path):
    return json.loads((path/"metrics.json").read_bytes()),[json.loads(row) for row in (path/"trace.jsonl").read_bytes().splitlines()]

baseline,full,compact=map(Path,sys.argv[1:])
original,a=load(baseline)
current,b=load(full)
short,c=load(compact)
def require(condition,label):
    if not condition:
        raise ValueError(label)
require(original["adapter"]==current["adapter"]==short["adapter"],"adapter")
require(current["executable"]==short["executable"],"candidate changed")
require([row["request"]["params"] for row in a]==[row["request"]["params"] for row in b]==[row["request"]["params"] for row in c[1:]],"trajectory")
require(current["same_report"],"post-failure inspection differs")
require(current["hashes"]==short["hashes"],"feedback changed output")
for name,expected in original["hashes"].items():
    if name.endswith(".mgb"):
        old=glb(baseline/name)
        new=glb(full/name)
        require(new[0]=="Mandrel" and old[1:]==new[1:],name)
    else:
        require(current["hashes"][name]==expected,name)
require((baseline/"session.json").read_bytes()==(full/"session.json").read_bytes()==(compact/"session.json").read_bytes(),"saved project")
for i,(x,y,z) in enumerate(zip(a,b,c[1:],strict=True)):
    old,now,reduced=(t["result"]["structuredContent"] for t in (x,y,z))
    require(old.get("error",{}).get("code")==now.get("error",{}).get("code")==reduced.get("error",{}).get("code"),f"error at {i}")
    if "results" in now:
        for prev,actual,brief in zip(old["results"],now["results"],reduced["results"],strict=True):
            for k in ("status","verified","model_to_image","max_upper_px","max_lower_px","rms_px","limit_px","alignment_status"):
                if k in prev:
                    require(prev[k]==actual[k]==brief["result"][k],f"{i} {k}")
            for k in ("after","reload"):
                if isinstance(actual.get(k),dict) and "max_upper_px" in actual[k]:
                    require(prev[k]["max_upper_px"]==actual[k]["max_upper_px"]==brief["result"][k]["max_upper_px"],f"{i} {k}")
    if "total" in now:
        require(now["total"]==old["total"],"scene metrics")
        for k in ("vertices","triangles"):
            require(now["total"][k]==reduced["total"][k],k)
for path in (baseline,full,compact):
    proof=json.loads((path/"verification.json").read_bytes())
    require(proof["before_save"]==proof["reload"] and proof["verified"] and proof["reload"]["max_upper_px"]<=Fraction("0.5"),"reloaded evidence")
for field in ("calls","rx","structured_bytes","tx","peak_working_set","preview_ms"):
    print(field,*[m[field] for m in (original,current,short)])
print("max_px",proof["reload"]["max_upper_px"])
print("All compared meshes, BIN payloads, masks, diagnostic images, errors and projection bounds match.")
