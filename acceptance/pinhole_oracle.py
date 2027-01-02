"""Independent development oracle. Read integer geometry and RGBA PNG, shoot
world rays, intersect via triangle-plane and edge tests. No engine imports."""
import hashlib
import json
from pathlib import Path
import random
import subprocess
import sys

from integer_oracle import decode, require

def sub(a,b):
    return tuple(x-y for x,y in zip(a,b))

def dot(a,b):
    return sum(x*y for x,y in zip(a,b))

def cross(a,b):
    x,y,z=a
    u,v,w=b
    return y*w-z*v,z*u-x*w,x*v-y*u

def normal(n):
    # Quantize by testing unit-normal components against the RGB decision planes.
    def code(c):
        target=255*c
        r=dot(n,n)
        low,high=0,255
        while low<high:
            m=(low+high+1)//2
            bound=2*m-256
            if target*abs(target)>=bound*abs(bound)*r:
                low=m
            else:
                high=m-1
        return low
    return [code(c) for c in n]

def inverse(q):
    x,y,z,w=q
    return [(w*w+x*x-y*y-z*z,2*(x*y+z*w),2*(x*z-y*w)),
            (2*(x*y-z*w),w*w-x*x+y*y-z*z,2*(y*z+x*w)),
            (2*(x*z+y*w),2*(y*z-x*w),w*w-x*x-y*y+z*z)]

def recompute(asset,view):
    w,h=view["size"]
    mode=view["pass"]
    p=view["perspective"]
    q=p["rotation_xyzw"]
    mat=inverse(q)
    near,far=p["clip_nm"]
    eye=p["eye_nm"]
    stride=p["units_per_px"]
    u,v=p["principal"]
    plane=2*p["focal"]*dot(q,q)
    faces=[]
    for i,m in enumerate(sorted(asset["parts"],key=lambda m:m["id"]),1):
        for f in m["faces"]:
            t=[m["vertices_nm"][k] for k in f]
            k=t.index(min(t))
            t=t[k:]+t[:k]
            a,b,c=t
            n=cross(sub(b,a),sub(c,a))
            offset=dot(n,sub(a,eye))
            if not offset:
                continue
            edges=[(cross(n,sub(end,start)),sub(eye,start)) for start,end in zip(t,t[1:]+t[:1])]
            color={"depth":[0,0,0],"base_color":m["rgb"],"world_normal":normal(n),"part_id":list(i.to_bytes(3,"little"))}[mode]
            faces.append(((m["id"],t),n,offset,edges,bytes(color+[255])))
    out=bytearray()
    for row in range(h):
        for col in range(w):
            d=((2*col+1)*stride-2*u,(2*row+1)*stride-2*v,2*p["focal"])
            direction=tuple(dot(a,d) for a in mat)
            best=None
            pixel=bytes(4)
            for key,n,num,edges,color in faces:
                den=dot(n,direction)
                if not den or den*num<=0:
                    continue
                den,num=abs(den),abs(num)
                if not near*den<=plane*num<=far*den:
                    continue
                if best and (num*best[1],key)>=(best[0]*den,best[2]):
                    continue
                if any(den*dot(e,a)+num*dot(e,direction)<0 for e,a in edges):
                    continue
                best=num,den,key
                pixel=color
            if mode=="depth" and best:
                low,high=view["depth_nm"]
                scaled=(plane*best[0]-best[1]*low)*65535
                divisor=best[1]*(high-low)
                code=(2*scaled+divisor)//(2*divisor)
                pixel=code.to_bytes(2,"big")+bytes([255,255])
            out.extend(pixel)
    return out

def scenarios(seed):
    rng=random.Random(seed)
    def part(i,points,faces=None):
        return dict(id=str(i),rgb=[rng.randrange(256) for _ in range(3)],vertices_nm=points,faces=faces or [[0,1,2]])
    lens=dict(eye_nm=[0,0,0],rotation_xyzw=[0,0,0,1],principal=[60,44],focal=71,units_per_px=2,clip_nm=[3,200])
    parts=[part("clip",[[-14,-8,-5],[12,-7,24],[2,15,32]]),
           part("cross",[[2,-6,4],[-8,5,23],[19,17,300]]),
           part("back",[[-10,-8,10],[10,8,10],[10,-8,10],[-10,8,10]],[[0,1,2],[3,1,0]]),
           part("near",[[0,0,3],[2,0,3],[0,2,3]]),
           part("behind",[[-7,-7,-30],[22,1,-1],[0,1,-20]])]
    yield parts,lens
    shift=[10**18,-10**18,10**17]
    moved=[dict(m,vertices_nm=[[x*7+y for x,y in zip(p,shift)] for p in reversed(m["vertices_nm"])],
                faces=[[len(m["vertices_nm"])-1-i for i in f] for f in reversed(m["faces"])]) for m in reversed(parts)]
    yield moved,dict(lens,eye_nm=shift,rotation_xyzw=[0,0,0,-37],clip_nm=[21,1400],principal=[180,132],focal=213,units_per_px=6)
    for q in ([3,-1,5,15],[0,0,7,7],[0,1,0,0]):
        yield parts,dict(lens,rotation_xyzw=q,principal=[41,38])
    k=10**17
    big=[part(i,[[rng.randrange(-k,k),rng.randrange(-k,k),rng.randrange(k//4,k*2)] for _ in range(3)]) for i in range(7)]
    yield big,dict(lens,rotation_xyzw=[1,2,3,10**16+7],clip_nm=[1,3*k])
    pair=[part("a",[[-k,-k,k],[k,-k,k],[0,k,k]]),part("b",[[-k,-k,k],[k,-k,k-1],[0,k,k]])]
    yield pair,dict(lens,clip_nm=[k-1,k])
    yield [dict(p,vertices_nm=pair[0]["vertices_nm"]) for p in pair],dict(lens,clip_nm=[k-1,k])
    for _ in range(2):
        yield [part(i,[[rng.randrange(-80,81) for _ in range(3)] for _ in range(3)]) for i in range(6)],dict(lens,
            rotation_xyzw=[rng.randrange(-30,30) for _ in range(4)],eye_nm=[-8,2,-11],focal=rng.randrange(38,104))

def main():
    exe,root=map(lambda v:Path(v).resolve(),sys.argv[1:3])
    adapter,seed=sys.argv[3],int(sys.argv[4])
    require(adapter=="hardware","physical hardware required")
    root.mkdir(parents=True)
    digest=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
    binary=digest(exe)
    jobs={}
    for i,(parts,p) in enumerate(scenarios(seed)):
        for mode in ("base_color","world_normal","part_id"):
            name=f"{i}-{mode}"
            d=root/name
            d.mkdir()
            (d/"source.json").write_text(json.dumps(dict(format="mandrel-nm-1",parts=parts)))
            job=dict(source="source.json",save="asset.json",render=dict(adapter=adapter,path="frame.png",size=[61,45],perspective=p,**{"pass":mode}))
            (d/"job.json").write_text(json.dumps(job))
            jobs[name]=[digest(d/"source.json"),digest(d/"job.json")]
    (root/"frozen.json").write_text(json.dumps(dict(binary=binary,seed=seed,jobs=jobs)))
    results={}
    for name,hashes in jobs.items():
        d=root/name
        require(digest(exe)==binary,"changed executable")
        r=subprocess.run([exe,"job.json"],cwd=d,capture_output=True)
        (d/"report.json").write_bytes(r.stdout if not r.returncode else r.stderr)
        require(not r.returncode,str(r.stderr[:300]))
        require([digest(d/"source.json"),digest(d/"job.json")]==hashes,"changed input")
        asset=json.loads((d/"asset.json").read_bytes())
        require(asset==json.loads((d/"source.json").read_bytes()),"delivery mismatch")
        view=json.loads((d/"job.json").read_bytes())["render"]
        report=json.loads(r.stdout)["render"]
        device=report["adapter"]
        require(device["requested"]==device["actual"]==adapter and device["name"].strip(),device)
        require(report["pass"]==view["pass"],"pass")
        expected=recompute(asset,view)
        size,data=decode((d/"frame.png").read_bytes())
        require(size==view["size"],"frame dimensions")
        if data!=expected:
            k=next(i for i,(v,e) in enumerate(zip(data,expected)) if v!=e)
            raise ValueError(f"{name} byte {k}: {data[k]} vs {expected[k]}")
        results[name]=dict(frame=digest(d/"frame.png"),coverage=sum(bool(x) for x in expected[3::4]))
        if name.startswith("1-"):
            require(results[name]==results["0-"+name[2:]],"equivalent scenes")
        (root/"results.json").write_text(json.dumps(results,indent=2))
    print(adapter,len(results),"verified",flush=True)

if __name__=="__main__":
    main()
