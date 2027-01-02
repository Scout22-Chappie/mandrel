"""Development-only metamorphic checks against a frozen build."""
from fractions import Fraction
import exact_json as json
from pathlib import Path
import shutil
import subprocess
import sys
from prism_oracle import evaluate

exe,image,out=map(lambda s:Path(s).resolve(),sys.argv[1:])
out.mkdir(parents=True)
template=json.loads(Path("acceptance/single-view.json").read_bytes())
def run(folder,commands):
    name="local-job.json"
    (folder/name).write_text(json.dumps(commands))
    result=subprocess.run([exe,"studio",name],cwd=folder,capture_output=True)
    if result.returncode:
        raise RuntimeError(result.stderr.decode()[:900])
    return json.loads(result.stdout)["results"]

def case(i):
    d=out/str(i)
    d.mkdir()
    name=f"source-{i}.png"
    shutil.copyfile(image,d/name)
    job=json.loads(json.dumps(template))
    job[0]["image"]=name
    job[9]["spec"].update(optimize_rms=True,target_rms_px=Fraction("0.2"))
    return d,job

def check(condition,reason):
    if not condition:
        raise ValueError(reason)

results=[]
for i,(unit,principal,mirror) in enumerate([(1,[160,120],False),(Fraction("0.5"),[115,122],True),(3,[191,140],False)]):
    d,j=case(i)
    part=f"shell_{i}"
    line=f"frame_{i}"
    j[1]["camera"].update(principal_px=principal,lens=dict(kind="ortho",px_per_mm=unit))
    ring=[[35,41],[279,41],[279,198],[35,198]]
    cut=[[85,60],[87,60],[87,180],[85,180]]
    if mirror:
        ring=[[320-x,y] for x,y in ring[::-1]]
        cut=[[320-x,y] for x,y in cut[::-1]]
    if i==2:
        ring.insert(1,[91,41])
    j[2].update(points_px=ring,id=line,part=part)
    hole=dict(j[2],role="hole",id="bore",points_px=cut)
    j[3]["ids"]=[line,"bore"]
    j[4].update(part=part,outer=line,holes=["bore"])
    j[5]["vertices"]=list(range(2*(len(ring)+len(cut))))
    j[6]["motion"]["delta_mm"]=[Fraction("0.375")/unit,0,0]
    tiled=dict(j[10],tile_px=43,sheet="strips.png",overlay="strips-overlay.png",heatmap="strips-heat.png")
    job=j[:3]+[hole]+j[3:11]+[tiled]+j[11:]
    r=run(d,job)
    check(r[10]["rms_status"]=="met" and len(r[10]["iterations"])>0,"expected RMS correction")
    for k in ("coverage","iou","plane_fingerprints"):
        check(r[11]["render"][k]==r[12]["render"][k],f"seam mismatch {k}")
    check(r[11]["render"]["coverage"]==244*157-240,"coverage excluding narrow aperture")
    proof=evaluate(d/"expected.json",d/"verified.mgb")
    check(proof["status"]=="pass","independent ring distance")
    volume=r[-1]["reload"]["prism"]["sections"][0]["volume_mm3"]
    check(abs(volume-Fraction(244*157-240)*12/unit**2)<Fraction("0.2"),"area scale")
    results.append(dict(unit=unit,mirror=mirror,volume=volume,oracle=proof))

d,j=case("joint")
j[2]["points_px"]=[[30,45],[120,45],[120,135],[30,135]]
second=dict(j[2],part="second",id="other",points_px=[[160,45],[246,45],[246,135],[160,135]])
def select(n,name):
    return dict(op="modify_region",spec=dict(key=dict(node=n,primitive=0),mode="part",name=name))
def move(dx):
    return dict(op="move",motion=dict(kind="translate",delta_mm=[dx,0,0]))
job=j[:5]+[second,dict(op="redline_lock",ids=["other"]),dict(j[4],part="second",outer="other"),
           select(0,"first"),move(Fraction("0.1875")),select(1,"second"),move(-Fraction("0.1875")),
           dict(op="solve_regions",names=["second","first"]),j[7],j[9],j[-1]]
r=run(d,job)
check(r[-2]["before"]["status"]=="pass" and r[-2]["before"]["rms_px"]>Fraction("0.2") and r[-2]["rms_status"]=="met" and len(r[-2]["iterations"][0]["updates"])==2,"joint RMS")
results.append(dict(joint=r[-2]["rms_status"],oracle=evaluate(d/"expected.json",d/"verified.mgb")))
check(results[-1]["oracle"]["status"]=="pass","assembly oracle")

d,j=case("native")
spec={"materials":[{"id":"ochre","color":[107,84,76]}],"parts":[{"part_id":"body","material":"ochre","shape":{"type":"box","size":[Fraction("0.04"),Fraction("0.02"),Fraction("0.03")]}}]}
(d/"source.json").write_text(json.dumps(spec))
j[2]["points_px"]=[[Fraction("119.625"),100],[Fraction("200.375"),100],[Fraction("200.375"),140],[Fraction("119.625"),140]]
j[9]["spec"]["parameters"]=[dict(pointer="/parts/0/shape/size/0",probe=Fraction("0.0001"),range=[Fraction("0.03"),Fraction("0.06")])]
key=dict(node=0,primitive=0)
job=[dict(op="native_open",path="source.json")]+j[:4]+[
    dict(op="bind_curve",id="body.outer",key=key,vertices=[7,6,2,3],back=[4,5,1,0],thickness_mm=30),
    dict(op="modify_region",spec=dict(key=key,mode="binding",name="body.outer")),
    j[7],j[9],dict(j[-1],path="tuned.json")]
r=run(d,job)
check(r[-2]["before"]["status"]=="pass" and r[-2]["before"]["rms_px"]>Fraction("0.2") and r[-2]["rms_status"]=="met","native parameter RMS")
from mgb_oracle import unique,reject
import json as wire
size=wire.loads((d/"tuned.json").read_bytes(),object_pairs_hook=unique,parse_float=reject)["parts"][0]["shape"]["size"]
check(abs(size[0]-Fraction("0.040375"))<Fraction("1e-7") and [v*(1<<128) for v in size[1:]]==[round(Fraction(n,100)*(1<<128)) for n in (2,3)],"native dimensions")
results.append(dict(native=r[-2]["rms_status"],size=size))
(out/"variants.json").write_text(json.dumps(results,default=str,indent=2))
print(len(results),"metamorphic and parameter checks passed")
