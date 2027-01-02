"""Black box camera contract violations. Inputs are native geometry recipes."""
import argparse
import json
from pathlib import Path
import subprocess

parser=argparse.ArgumentParser()
parser.add_argument("exe",type=Path)
parser.add_argument("out",type=Path)
parser.add_argument("--device",choices=("cpu","hardware","all"),default="all")
args=parser.parse_args()
exe,out=args.exe.resolve(),args.out.resolve()
out.mkdir(parents=True)
p=dict(eye_nm=[0,0,0],rotation_xyzw=[0,0,0,1],principal=[6,8],focal=11,units_per_px=2,clip_nm=[1,50])
draw=dict(size=[13,15],adapter="hardware",path="frame.png")
ortho=dict(draw,origin_nm=[0,0],step_nm=1)
camera=dict(draw,perspective=p)
cases=[
    ("ambiguous",dict(ortho,perspective=p),"invalid_integer_asset"),
    ("missing",draw,"invalid_integer_asset"),
    ("zero_rotation",dict(draw,perspective=dict(p,rotation_xyzw=[0]*4)),"invalid_integer_asset"),
    ("focal",dict(draw,perspective=dict(p,focal=-1)),"invalid_integer_asset"),
    ("range",dict(draw,perspective=dict(p,clip_nm=[10,9])),"invalid_integer_asset"),
    ("too_many",dict(camera,size=[4097,1],samples=16),"resource_limit"),
    ("msaa_id",dict(camera,samples=4,**{"pass":"part_id"}),"invalid_integer_asset"),
    ("untyped_depth",dict(ortho,depth_nm=[0,1]),"invalid_integer_asset"),
    ("unbounded_depth",dict(camera,**{"pass":"depth"}),"invalid_integer_asset"),
]
# These checks need the winning plane ID from a real GPU readback.
readback=[
    ("out_of_range",dict(ortho,depth_nm=[10,12],**{"pass":"depth"}),"depth_out_of_range"),
    ("perspective_out_of_range",dict(camera,depth_nm=[12,20],**{"pass":"depth"}),"depth_out_of_range"),
]
recipe=dict(id="flange",ring_nm=[[0,0],[13,0],[13,15],[0,15]],rgb=[17,19,23],z_nm=[7,14])
if args.device == "hardware":
    cases=readback
elif args.device == "all":
    cases+=readback
for name,view,code in cases:
    d=out/name
    d.mkdir()
    (d/"job.json").write_text(json.dumps(dict(extrude=[recipe],save="mesh.json",render=view)))
    r=subprocess.run([exe,"job.json"],cwd=d,capture_output=True)
    (d/"response.json").write_bytes(r.stderr or r.stdout)
    if not r.returncode or json.loads(r.stderr)["error"]["code"]!=code:
        raise ValueError((name,r.stderr[:256]))
    if (d/"frame.png").exists() or (d/"mesh.json").exists():
        raise ValueError("unexpected output "+name)
print(len(cases),"camera violations rejected without writing assets")
