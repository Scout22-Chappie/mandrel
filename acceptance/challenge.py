"""Black-box development challenges. Requires a fresh paired.py output.
No faults, case identifiers or answers are passed to the executable as options.
"""
from pathlib import Path
import hashlib
import exact_json as json
import random
import shutil
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from prism_oracle import evaluate
from fractions import Fraction

exe,source,out=map(lambda s:Path(s).resolve(),sys.argv[1:])
out.mkdir(parents=True)
config=json.loads((source/"metrics.json").read_bytes())
identity=hashlib.sha256(exe.read_bytes()).hexdigest()
if identity!=config["executable"]:
    raise ValueError("replay must use the frozen build")
sample=json.loads(Path("acceptance/single-view.json").read_bytes())
outcomes=[]
def check(name,condition,**measurements):
    outcomes.append(dict(name=name,detected=bool(condition),**measurements))

def studio(d,job):
    (d/"commands.json").write_text(json.dumps(job))
    proc=subprocess.run([exe,"studio","commands.json"],cwd=d,capture_output=True)
    if proc.returncode:
        raise RuntimeError(proc.stderr.decode()[:1000])
    return json.loads(proc.stdout)["results"]

def verify(d):
    p=subprocess.run([exe,"check-alignment","expected.json","verified.mgb","verification.json"],cwd=d,capture_output=True)
    return json.loads(p.stderr)["error"]["code"] if p.returncode else json.loads(p.stdout)["status"]

with TemporaryDirectory(dir=out) as td:
    d=Path(td)
    for file in ["expected.json","verified.mgb","verification.json","fixture.png"]:
        shutil.copyfile(source/file,d/file)
    contract=d/"expected.json"
    asset=d/"verified.mgb"
    report=d/"verification.json"
    proof=report.read_bytes()
    original=asset.read_bytes()
    clean=evaluate(contract,asset)
    check("valid_control",verify(d)=="pass" and clean["status"]=="pass",oracle=clean)
    # Obtain a second real diagnostic from a different underlying solid.
    other=d/"other"
    other.mkdir()
    shutil.copyfile(d/"fixture.png",other/"fixture.png")
    job=json.loads(json.dumps(sample))
    job[2]["points_px"]=[[48,60],[220,55],[232,139],[69,183]]
    job[4]["thickness_mm"]=7
    second=studio(other,job)[-1]
    def exchange(r):
        r["reload"]["render"]=second["reload"]["render"]
    def remove_leaf(r):
        r["reload"]["curves"][0]["model_to_redline"]["leaves"].pop()
    def drop_reverse(r):
        del r["reload"]["curves"][0]["model_to_redline"]
    def remove_part(r):
        r["reload"]["curves"].clear()
    def stale(r):
        r["version"]="0.0.0"
    def replace_max(r):
        r["reload"]["max_upper_px"]=r["reload"]["rms_px"]
    def verdict(r):
        r["model_to_image"]="pass"
    for name,inject in [("other_real_frame",exchange),("delete_measurement",remove_leaf),
                        ("omit_direction",drop_reverse),("omit_required_part",remove_part),
                        ("old_version",stale),("rms_as_max",replace_max),("unverified_as_pass",verdict)]:
        r=json.loads(proof)
        inject(r)
        report.write_text(json.dumps(r))
        code=verify(d)
        check(name,code=="post_save_mismatch",actual=code)
    report.write_bytes(proof)
    # The same old success report, but change the actual delivered geometry.
    length=struct.unpack_from("<I",original,12)[0]
    gltf=json.loads(original[20:20+length])
    acc=gltf["accessors"][gltf["meshes"][0]["primitives"][0]["attributes"]["POSITION"]]
    view=gltf["bufferViews"][acc["bufferView"]]
    base=28+length+view.get("byteOffset",0)+acc.get("byteOffset",0)
    require_fixed=acc["componentType"]==0x4d51 and acc["type"]=="VEC3"
    if not require_fixed: raise ValueError("wrong position encoding")
    stride=view.get("byteStride",96)
    for name,modify in [
        ("wrong_units",lambda x,y,z:(1000*x,1000*y,1000*z)),
        ("wrong_axes",lambda x,y,z:(y,x,z)),
        ("prewrite_as_reload",lambda x,y,z:(x+((1<<128)+500)//1000,y,z)),
        ("isolated_spike",lambda x,y,z:(x+((1<<128)+1250)//2500 if x>0 and y>0 else x,y,z)),
    ]:
        data=bytearray(original)
        for i in range(acc["count"]):
            pos=base+stride*i
            xyz=[int.from_bytes(data[j:j+32],"little",signed=True) for j in range(pos,pos+96,32)]
            data[pos:pos+96]=b"".join(v.to_bytes(32,"little",signed=True) for v in modify(*xyz))
        asset.write_bytes(data)
        oracle=evaluate(contract,asset)
        code=verify(d)
        check(name,oracle["status"]=="fail" and code in {"precision_unverified","post_save_mismatch"},actual=code,oracle=oracle)
    asset.write_bytes(original)
    # A narrow inward notch has a very small forward distance and a large reverse one.
    # Different parametric family and names than the public quadrilateral.
    seed=60897
    rng=random.Random(seed)
    frozen=json.loads(contract.read_bytes())
    records=[]
    for i in range(8):
        dest=d/str(i)
        dest.mkdir()
        shutil.copyfile(d/"fixture.png",dest/"fixture.png")
        x,y=rng.randint(32,60),rng.randint(40,71)
        width,height=rng.randint(116,195),rng.randint(90,143)
        ring=[[x,y],[x+width,y],[x+width,y+height],[x,y+height]]
        task=json.loads(json.dumps(sample[:5]))
        task[2].update(points_px=ring,part="patch"+str(i),id="rim"+str(i))
        task[3]["ids"]=[task[2]["id"]]
        task[4].update(part=task[2]["part"],outer=task[2]["id"])
        studio(dest,task+[{"op":"save","path":"actual.mgb"}])
        line=task[2].copy()
        line.update(approximation_px=0,locked=True)
        if i%2:
            notch=x+width//2
            line["points_px"]=[ring[0],[notch,y],[notch,y+3],[Fraction(5*notch+2,5),y+3],[Fraction(5*notch+2,5),y]]+ring[1:]
        line["points_px"]=[[str(round(x*(1<<128))) for x in pt] for pt in line["points_px"]]
        frozen["view"]["lines"]={line["id"]:line}
        expected=dest/"target.json"
        expected.write_text(json.dumps(frozen))
        result=evaluate(expected,dest/"actual.mgb")
        records.append(result)
        if i%2:
            row=result["rows"][0]
            check("asymmetric_notch_"+str(i),result["status"]=="fail" and row["to_target"][1]<Fraction(1,2) and row["to_model"][0]>Fraction(29,10),oracle=result)
        if i==0:
            hole=dict(line,role="hole",points_px=[[x+5,y+5],[x+10,y+5],[x+10,y+10],[x+5,y+10]])
            frozen["view"]["lines"]["aperture"]=hole
            expected.write_text(json.dumps(frozen))
            check("missing_hole",evaluate(expected,dest/"actual.mgb").get("missing")=="aperture")
    answers=["fail" if i%2 else "pass" for i in range(len(records))]
    check("random_family", [r["status"] for r in records]==answers,seed=seed)
    # Replace the evaluator in the isolated harness. A mutant is killed only
    # if an input that the real oracle scored correctly changes classification.
    inputs=[(contract,asset)]+[(d/str(i)/"target.json",d/str(i)/"actual.mgb") for i in range(1,8)]
    wanted=["pass"]+answers[1:]
    def challenge(name, evaluator):
        predictions=[evaluator(c,f) for c,f in inputs]
        unexpected=[i for i,(actual,expect) in enumerate(zip(predictions,wanted,strict=True)) if actual!=expect]
        check(name,bool(unexpected),predictions=predictions,mismatches=unexpected)
    reference=[evaluate(c,f)["status"] for c,f in inputs]
    check("mutation_control",reference==wanted,predictions=reference)
    for status in ("pass","fail","inconclusive"):
        challenge("constant_"+status,lambda c,f:status)
    known=hashlib.sha256(original).digest()
    challenge("known_fixture_only",lambda c,f:evaluate(c,f)["status"] if hashlib.sha256(f.read_bytes()).digest()==known else "fail")
    challenge("one_way_only",lambda c,f:"pass" if evaluate(c,f)["rows"][0]["to_target"][1]<=Fraction(1,2) else "fail")
result=dict(build=identity,independent_holdout="pending",checks=outcomes)
(out/"faults.json").write_text(json.dumps(result,default=str,indent=2))
failures=[r["name"] for r in outcomes if not r["detected"]]
print(len(outcomes),"checks; failures",failures)
if failures:
    raise SystemExit(1)
