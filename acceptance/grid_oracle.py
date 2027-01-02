"""Expanded world-ray oracle for integer multisampling and linear depth."""
from functools import lru_cache
from pathlib import Path
import hashlib
import json
import struct
import subprocess
import sys
import zlib
from integer_oracle import decode,require
from pinhole_oracle import scenarios,recompute


def gray(data):
    # The depth PNG has two big-endian 16-bit channels per pixel.
    require(data[:8]==b"\x89PNG\r\n\x1a\n","signature")
    body=bytearray()
    i=8
    while i<len(data):
        n,key=struct.unpack_from(">I4s",data,i)
        b=data[i+8:i+8+n]
        require(zlib.crc32(key+b)==int.from_bytes(data[i+8+n:i+12+n],"big"),"crc")
        i+=12+n
        if key==b"IHDR":
            w,h,*spec=struct.unpack(">IIBBBBB",b)
            require(spec==[16,4,0,0,0],"gray alpha 16")
        elif key==b"IDAT":
            body.extend(b)
        elif key==b"IEND":
            break
    raw=zlib.decompress(body)
    require(i==len(data) and key==b"IEND" and len(raw)==h*(1+4*w),"length")
    prev=[0]*(w*4)
    out=bytearray()
    for i in range(0,len(raw),4*w+1):
        row=[]
        for j,value in enumerate(raw[i+1:i+1+w*4]):
            a,b,c=(row[j-4] if j>=4 else 0),prev[j],(prev[j-4] if j>=4 else 0)
            paeth=min((a,b,c),key=lambda x:abs(a+b-c-x))
            row.append((value+[0,a,b,(a+b)//2,paeth][raw[i]])%256)
        out.extend(row)
        prev=row
    return [w,h],out

# Independent 160-bit comparison against the nonlinear transfer curve.
ONE=(1<<160)*510*323
@lru_cache(None)
def linear(k):
    if k<=20:
        return k*25*ONE//(510*323)
    a=(k*1000+55*510)**12*ONE**5
    b=(1055*510)**12
    lo,hi=0,ONE
    while hi-lo>1:
        m=(lo+hi)//2
        if m**5*b<=a:
            lo=m
        else:
            hi=m
    return lo

@lru_cache(None)
def encode(total,count):
    lo,hi=0,255
    while lo<hi:
        k=(lo+hi+1)//2
        threshold=linear(2*k-1)*count
        if total>threshold or total==threshold and k%2==0:
            lo=k
        else:
            hi=k-1
    return lo

def supersample(asset,v,factor):
    w,h=v["size"]
    p=v["perspective"]
    lens=dict(p,principal=[k*factor for k in p["principal"]],focal=p["focal"]*factor)
    raw=recompute(asset,dict(v,size=[w*factor,h*factor],perspective=lens))
    out=bytearray()
    for y in range(h):
        for x in range(w):
            offsets=[4*((y*factor+j)*w*factor+x*factor+i) for j in range(factor) for i in range(factor)]
            for c in range(3):
                out.append(encode(sum(linear(2*raw[t+c]) for t in offsets),len(offsets)))
            q,r=divmod(sum(raw[t+3] for t in offsets),len(offsets))
            out.append(q+int(2*r>len(offsets) or 2*r==len(offsets) and q%2==1))
    return out

def main():
    exe,root=map(lambda v:Path(v).resolve(),sys.argv[1:3])
    adapter,seed=sys.argv[3],int(sys.argv[4])
    require(adapter=="hardware","physical hardware required")
    root.mkdir(parents=True)
    digest=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
    binary=digest(exe)
    jobs={}
    for i,(parts,p) in enumerate(scenarios(seed)):
        for factor in (1,2,4):
            d=root/f"{i}-{factor}"
            d.mkdir()
            (d/"source.json").write_text(json.dumps(dict(format="mandrel-nm-1",parts=parts)))
            view=dict(adapter=adapter,path="frame.png",size=[37,27],perspective=p,samples=factor**2)
            view["pass"]="depth" if factor==1 else "base_color"
            if factor==1:
                view["depth_nm"]=p["clip_nm"]
            (d/"job.json").write_text(json.dumps(dict(source="source.json",save="actual.json",render=view)))
            jobs[d.name]=[digest(d/"source.json"),digest(d/"job.json")]
    (root/"frozen.json").write_text(json.dumps(dict(binary=binary,seed=seed,jobs=jobs)))
    results={}
    for name,hashes in jobs.items():
        d=root/name
        require(digest(exe)==binary,"changed executable")
        r=subprocess.run([exe,"job.json"],cwd=d,capture_output=True)
        (d/"report.json").write_bytes(r.stdout if not r.returncode else r.stderr)
        require(not r.returncode,str(r.stderr[:320]))
        require([digest(d/"source.json"),digest(d/"job.json")]==hashes,"changed inputs")
        asset=json.loads((d/"actual.json").read_bytes())
        require(asset==json.loads((d/"source.json").read_bytes()),"changed asset")
        view=json.loads((d/"job.json").read_bytes())["render"]
        report=json.loads(r.stdout)["render"]
        device=report["adapter"]
        require(device["requested"]==device["actual"]==adapter and device["name"].strip(),device)
        require(report["samples"]==view["samples"],"sample count")
        factor=int(name.split("-")[1])
        frame=(d/"frame.png").read_bytes()
        if factor==1:
            size,actual=gray(frame)
            expected=recompute(asset,view)
        else:
            size,actual=decode(frame)
            expected=supersample(asset,view,factor)
        require(size==view["size"],"size")
        if actual!=expected:
            k=next(i for i,(x,y) in enumerate(zip(actual,expected)) if x!=y)
            raise ValueError(f"{name} byte {k} expected {expected[k]} got {actual[k]}")
        results[name]=digest(d/"frame.png")
        if name.startswith("1-"):
            require(results[name]==results["0-"+str(factor)],"equivalent scenes")
        (root/"results.json").write_text(json.dumps(results,indent=2))
    print(adapter,len(results),"grid/depth frames verified")

if __name__=="__main__":
    main()
