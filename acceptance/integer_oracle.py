"""Development-only integer reference. Reads the delivered files and all pixels.
Use python -B acceptance/integer_oracle.py EXE NEW_FOLDER hardware SEED
"""
import hashlib
import json
import random
import struct
import subprocess
import sys
import zlib
from pathlib import Path


def require(value, message):
    if not value:
        raise ValueError(message)


def decode(data):
    require(data[:8] == b"\x89PNG\r\n\x1a\n", "PNG signature")
    i, body = 8, bytearray()
    while i < len(data):
        n, tag = struct.unpack_from(">I4s", data, i)
        block = data[i+8:i+8+n]
        require(zlib.crc32(tag+block) == int.from_bytes(data[i+8+n:i+12+n],"big"), "CRC")
        i += n+12
        if tag == b"IHDR":
            w,h,*layout = struct.unpack(">IIBBBBB",block)
            require(layout == [8,6,0,0,0],"expected packed RGBA8")
        elif tag == b"IDAT":
            body.extend(block)
        elif tag == b"IEND":
            break
    require(i == len(data) and tag==b"IEND","trailing or truncated data")
    body = zlib.decompress(body)
    require(len(body)==h*(4*w+1),"scanline size")
    pixels = bytearray()
    for y in range(h):
        i = y*(4*w+1)
        mode=body[i]
        require(mode<=4,"invalid filter")
        for x in range(4*w):
            a=pixels[-4] if x>=4 else 0
            b=pixels[-4*w] if y else 0
            c=pixels[-4*w-4] if y and x>=4 else 0
            paeth=min((a,b,c),key=lambda v:abs(a+b-c-v))
            pixels.append((body[i+1+x]+(0,a,b,(a+b)//2,paeth)[mode])%256)
    return [w,h],pixels


def verify(asset,cam,data):
    size,pixels=decode(data)
    require(size==cam['size'],"camera size")
    w,h=size
    # Direct ray/plane intersections. Test all projected triangles per pixel.
    fs=[]
    for part in asset['parts']:
        for face in part['faces']:
            a,b,c=(part['vertices_nm'][j] for j in face)
            dx,dy=b[0]-a[0],b[1]-a[1]
            ex,ey=c[0]-a[0],c[1]-a[1]
            den=dx*ey-dy*ex
            if den:
                fs.append((part,a,b,c,dx,dy,ex,ey,den))
    sx,sy=cam['origin_nm']
    step=cam['step_nm']
    for v in range(h):
        for u in range(w):
            best=None
            color=[0]*4
            for part,a,b,c,dx,dy,ex,ey,den in fs:
                x=2*(sx-a[0])+(2*u+1)*step
                y=2*(sy-a[1])+(2*v+1)*step
                sign=1 if den>0 else -1
                s,t,d=(x*ey-y*ex)*sign,(y*dx-x*dy)*sign,2*abs(den)
                if min(s,t,d-s-t)<0:
                    continue
                n=a[2]*d+s*(b[2]-a[2])+t*(c[2]-a[2])
                if best is None or (n*best[1],part['id'])<(best[0]*d,best[2]):
                    best=(n,d,part['id'])
                    color=part['rgb']+[255]
            start=4*(v*w+u)
            require(list(pixels[start:start+4])==color,f"wrong pixel {u} {v} expected {color}")


def cases(rng):
    def obj(name,points,rgb,faces=None):
        return dict(id=name,rgb=rgb,vertices_nm=points,faces=faces or [[0,1,2]])
    def record(parts,w=71,h=39,origin=(0,0),step=1):
        return dict(format="mandrel-nm-1",parts=parts),dict(size=[w,h],origin_nm=list(origin),step_nm=step)
    k=(1<<63)-1
    a=obj("a",[[0,0,k],[k,0,k],[0,k,k]],[10,11,12])
    b=obj("b",[[0,0,k],[k,0,k-1],[0,k,k]],[242,37,99])
    yield record([a,b])
    yield record([a,dict(b,vertices_nm=a["vertices_nm"])])
    yield record([obj('full',[[-k,-k,-k],[k,-k,k],[-k,k,k]],[1,2,3])],83,23,[-40,-15])
    yield record([obj('outside',[[0,0,0],[1,2,3],[1,1,0]],[2,3,4])],17,29,[4,3])
    yield record([obj('rim',[[x,y,0] for d in (0,11) for x,y in ((d,d),(31-d,d),(31-d,31-d),(d,31-d))],[0,0,0],
                      [tri for i in range(4) for j in [(i+1)%4] for tri in [[i,j,j+4],[j+4,i+4,i]]])])
    yield record([obj('slope',[[0,0,k],[16384,0,-k],[16384,2,1]],[5,19,100]),
                  obj('flat',[[0,0,0],[16384,0,0],[16384,2,0]],[50,49,109])],16384,1)
    for _ in range(5):
        parts=[obj(str(i),[[rng.randrange(-50,110),rng.randrange(-55,88),rng.randrange(-k,k)] for _ in range(3)],
                   [rng.randrange(256) for _ in range(3)]) for i in range(13)]
        yield record(parts)
        ox,oy=rng.randrange(-k//2,k//2),rng.randrange(-k//2,k//2)
        scale=rng.randrange(1,100000)
        moved=[dict(p,vertices_nm=[[x*scale+ox,y*scale+oy,z] for x,y,z in reversed(p['vertices_nm'])]) for p in reversed(parts)]
        yield record(moved,origin=(ox,oy),step=scale)


def main():
    exe=Path(sys.argv[1]).resolve()
    root=Path(sys.argv[2]).resolve()
    adapter,seed=sys.argv[3],int(sys.argv[4])
    require(adapter=="hardware","physical hardware required")
    root.mkdir(parents=True)
    digest=lambda path: hashlib.sha256(path.read_bytes()).hexdigest()
    frozen=digest(exe)
    jobs=[]
    for i,(asset,view) in enumerate(cases(random.Random(seed))):
        d=root/str(i)
        d.mkdir()
        (d/"input.json").write_text(json.dumps(asset))
        job=dict(source="input.json",save="actual.json",render=dict(view,adapter=adapter,path="actual.png"))
        (d/"job.json").write_text(json.dumps(job))
        jobs.append((digest(d/"input.json"),digest(d/"job.json")))
    (root/"frozen.json").write_text(json.dumps(dict(binary=frozen,seed=seed,jobs=jobs)))
    outcomes=[]
    for i,identity in enumerate(jobs):
        d=root/str(i)
        require(frozen==digest(exe),"build changed")
        r=subprocess.run([exe,"job.json"],cwd=d,capture_output=True)
        (d/"stdout.json").write_bytes(r.stdout)
        (d/"stderr.json").write_bytes(r.stderr)
        require(r.returncode==0,str(r.stderr))
        require(identity==(digest(d/"input.json"),digest(d/"job.json")),"changed stimulus")
        device=json.loads(r.stdout)["render"]["adapter"]
        require(device["requested"]==device["actual"]==adapter and device["name"].strip(),device)
        asset=json.loads((d/"actual.json").read_bytes())
        require(asset==json.loads((d/"input.json").read_bytes()),"reloaded asset")
        view=json.loads((d/"job.json").read_bytes())["render"]
        image=(d/"actual.png").read_bytes()
        verify(asset,view,image)
        if i>=6 and i%2:
            require(image==(root/str(i-1)/"actual.png").read_bytes(),"equivalent inputs")
        outcomes.append(dict(index=i,file=digest(d/"actual.json"),image=digest(d/"actual.png")))
        (root/"results.json").write_text(json.dumps(outcomes,indent=2))
    for bad in [root/"1"/"actual.png", root/"3"/"actual.png"]:
        try:
            verify(json.loads((root/"0"/"actual.json").read_bytes()),json.loads((root/"0"/"job.json").read_bytes())["render"],bad.read_bytes())
        except ValueError:
            continue
        raise AssertionError("accepted wrong diagnostic")
    print(adapter,len(outcomes),"frames verified including equivalent pairs, two injected mismatches rejected")


if __name__ == "__main__":
    main()
