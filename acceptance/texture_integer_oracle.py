"""Independent arithmetic on actual RGB maps and a supplied D3D owner mask.
This checks texture measurements, not whether UV ownership is geometrically valid.
"""
import json
import struct
import subprocess
import sys
from pathlib import Path
from fractions import Fraction
import zlib

from integer_oracle import decode,require


def rgb(data):
    require(data[:8]==b"\x89PNG\r\n\x1a\n","signature")
    i=8
    payload=bytearray()
    while i<len(data):
        n,key=struct.unpack_from(">I4s",data,i)
        chunk=data[i+8:i+8+n]
        require(zlib.crc32(key+chunk)==int.from_bytes(data[i+8+n:i+12+n],"big"),"CRC")
        i+=n+12
        if key==b"IHDR":
            w,h,bits,*rest=struct.unpack(">IIBBBBB",chunk)
            require(rest==[2,0,0,0] and bits in [8,16],"RGB PNG")
        elif key==b"IDAT":
            payload.extend(chunk)
        elif key==b"IEND":
            break
    data=zlib.decompress(payload)
    stride=3*bits//8
    length=w*stride
    require(len(data)==h*(length+1),"length")
    prev=[0]*length
    values=[]
    for start in range(0,len(data),length+1):
        row=bytearray()
        for j,x in enumerate(data[start+1:start+1+length]):
            a,b,c=(row[j-stride] if j>=stride else 0),prev[j],(prev[j-stride] if j>=stride else 0)
            p=min((a,b,c),key=lambda k:abs(a+b-c-k))
            row.append((x+(0,a,b,(a+b)//2,p)[data[start]])%256)
        if bits==16:
            values.extend(struct.iter_unpack(">HHH",row))
        else:
            values.extend(tuple(v*257 for v in item) for item in struct.iter_unpack("BBB",row))
        prev=row
    return [w,h],values


# Compute a separate logarithm by a series in (x-1)/(x+1), reduced to [1,2].
Q=1<<170
def log_ratio(a,b):
    u=(a-b)*Q//(a+b)
    term=u
    s=0
    for k in range(64):
        s+=term//(2*k+1)
        term=term*u*u//(Q*Q)
    return 2*s

def log(x):
    k=x.bit_length()-1
    return k*Q+log_ratio(x,1<<k)*Q//log_ratio(2,1)

def variance(data,scale):
    n=len(data)
    total=sum(data)
    return Fraction(sum((v*n-total)**2 for v in data),n**3*scale**2)

def verify(folder,report):
    size,mask=decode((folder/"owners.png").read_bytes())
    owners=[i[0] for i in struct.iter_unpack("<I",mask)]
    maps=[]
    for name in ("base_color","normal","orm"):
        dims,values=rgb((folder/(name+".png")).read_bytes())
        require(dims==size,"mismatched map")
        maps.append(values)
    light,rg,bg,gloss,ao=[],[],[],[],[]
    active,metal,slope=0,0,0
    hist=[0]*16
    for i,tag in enumerate(owners):
        if not tag:
            continue
        r,g,b=maps[0][i]
        light.append(213*r+715*g+72*b)
        rg.append(r-g)
        bg.append(b-g)
        occ,rough,m=maps[2][i]
        gloss.append(rough)
        ao.append(occ)
        metal+=int(m>=32768)
        x,y,z=(2*c-65535 for c in maps[1][i])
        d=Fraction(x*x+y*y,max(514,z)**2)
        slope+=d.numerator*Q//d.denominator
        active+=int(d>Fraction(9,62500))
        if i%size[0] and owners[i-1]==tag:
            step=max(abs(a-b) for a,b in zip(maps[0][i-1],maps[0][i]))
            hist[min((step+128)//257,15)]+=1
    n=len(light)
    require(report["texels"]==n and report["metal_texels"]==metal,"texels")
    count=sum(hist)
    entropy=Fraction(sum(v*(log(count)-log(v)) for v in hist if v),count*Q) if count else 0
    expected=dict(count=n,luma_std8=variance(light,257000),
                  chroma_std8=variance(rg,257)+variance(bg,257),gradient_entropy=entropy,
                  rms_slope=Fraction(slope,n*Q),active_fraction=Fraction(active,n),
                  roughness=variance(gloss,257),ao=variance(ao,257))
    seen=set()
    for ch,items in report["signals"].items():
        for key,metric in items.items():
            name=ch if key=="std8" else key
            exact=expected[name]
            lo,hi=(Fraction(int(metric[t]),int(metric["denominator"])) for t in ("low","high"))
            require(lo<=exact<=hi,(name,lo,exact,hi))
            require(metric["squared"]==(name in ["luma_std8","chroma_std8","rms_slope","roughness","ao"]),"units")
            seen.add(name)
    require(seen==set(expected),"missing records")


def main():
    exe,standalone,source,root=map(lambda v:Path(v).resolve(),sys.argv[1:5])
    adapter=sys.argv[5]
    root.mkdir(parents=True)
    # Take an existing original procedural regression recipe. Preserve all other
    # source tokens, including the original decimal literals of the legacy API.
    raw=source.read_bytes()
    require(raw.count(b'"bake":{')==1 and b'"bit_depth"' not in raw,"expected an unmodified bake recipe")
    for bits in [8,16]:
        d=root/str(bits)
        d.mkdir()
        art=raw.replace(b'"bake":{',b'"bake":{"bit_depth":'+str(bits).encode()+b',')
        (d/"art.json").write_bytes(art)
        result=subprocess.run([exe,"bake","art.json","--adapter",adapter],cwd=d,capture_output=True)
        require(result.returncode==0,str(result.stderr[:240]))
        (d/"baked.json").write_bytes(result.stdout)
        manifest=json.loads(result.stdout)
        require(manifest["adapter"]["actual"]==adapter,"adapter")
        for atlas,record in manifest["atlases"].items():
            job=d/atlas
            job.mkdir()
            entries={key:record["maps"][key]["file"] for key in ("base_color","normal","orm")}
            entries["owners"]=record["statistics"]["owner_map"]["file"]
            for channel,file in entries.items():
                (job/(channel+".png")).write_bytes((d/"art.maps"/file).read_bytes())
            request=dict(base_color="base_color.png",normal="normal.png",orm="orm.png",coverage="owners.png",coverage_encoding="rgba8_le",grade="production")
            (job/"job.json").write_text(json.dumps(request))
            blob=subprocess.check_output([standalone,"texture","job.json"],cwd=job)
            report=json.loads(blob)
            require(report["bits"]==bits,"precision")
            verify(job,report)
            (job/"actual.json").write_bytes(blob)
            bad=json.loads(json.dumps(report))
            del bad["signals"]["ao"]
            try:
                verify(job,bad)
            except ValueError:
                pass
            else:
                raise ValueError("deleted measurement not detected")
            request["normal"]="owners.png"
            (job/"wrong.json").write_text(json.dumps(request))
            r=subprocess.run([standalone,"texture","wrong.json"],cwd=job,capture_output=True)
            require(r.returncode and json.loads(r.stderr)["error"]["code"]=="invalid_map","wrong format")
            print(adapter,atlas,bits,report["texels"],"verified",flush=True)


if __name__=="__main__":
    main()
