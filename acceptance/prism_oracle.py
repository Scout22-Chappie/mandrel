"""Development oracle for continuous orthographic prism outlines, no Mandrel imports.
Intersect a source segment with the union of the target's round-ended strips.
This measures projection only. It does not certify materials, D3D or thickness.
"""
from collections import Counter
from fractions import Fraction as D
from math import isqrt
from pathlib import Path
import argparse
import json
import struct

def root(value, upper):
    # Bracket every irrational strip width with two rational endpoints.
    scale = 1 << 256
    n = value.numerator * scale * scale
    d = value.denominator
    lo = isqrt(n // d)
    return D(lo + int(upper and lo * lo * d < n), scale)


def coordinate(token):
    # Exact polygon files use Q127.128 integer strings. Unencoded
    # independent targets use JSON numbers in pixel units.
    if isinstance(token,str):
        n = int(token)
        require(str(n)==token and abs(n)<1<<255, "noncanonical contract value")
        return D(n,1<<128)
    require(type(token) in (int,D),"non-numeric coordinate")
    return D(token)


GUARD = D("1e-12")

def require(ok, message):
    if not ok:
        raise ValueError(message)

def minus(a,b):
    return (a[0]-b[0],a[1]-b[1])

def dot(a,b):
    return a[0]*b[0]+a[1]*b[1]

def cross(a,b):
    return a[0]*b[1]-a[1]*b[0]

def edges(ring):
    return zip(ring,ring[1:]+ring[:1])

def clip(interval,x,slope,minimum,maximum):
    if slope == 0:
        return interval if minimum<=x<=maximum else (1,0)
    t = sorted(((minimum-x)/slope,(maximum-x)/slope))
    return max(interval[0],t[0]),min(interval[1],t[1])

def covered(a,b,radius,upper=False):
    for p,q in edges(a):
        u=minus(q,p)
        length2=dot(u,u)
        require(length2>0,"degenerate source edge")
        spans=[]
        for s,t in edges(b):
            v=minus(t,s)
            vv=dot(v,v)
            require(vv>0,"degenerate target edge")
            w=minus(p,s)
            # Finite strip, then the two disks at its ends.
            along=clip((0,1),dot(w,v),dot(u,v),0,vv)
            width=radius*root(vv,upper)
            spans.append(clip(along,cross(w,v),cross(u,v),-width,width))
            for center in (s,t):
                offset=minus(center,p)
                det=radius*radius*length2-cross(offset,u)**2
                if det>=0:
                    x=dot(offset,u)
                    spans.append(((x-root(det,upper))/length2,(x+root(det,upper))/length2))
        end=0
        for left,right in sorted(spans):
            if left>end:
                break
            end=max(end,right)
        if end<1:
            return False
    return True

def bounds(a,b):
    lo,hi=D(0),D(1)
    while not covered(a,b,hi):
        hi*=2
        require(hi<=D("1e10"),"projection out of range")
    while hi-lo>D("1e-8"):
        mid=(hi+lo)/2
        if covered(a,b,mid):
            hi=mid
        elif not covered(a,b,mid,True):
            lo=mid
        else:
            # Keep the last proven bounds when a comparison straddles a root.
            break
    return [max(D(0),lo-GUARD),hi+GUARD]

def extract(file,cam):
    data=file.read_bytes()
    magic,version,length,n,tag=struct.unpack_from("<4sIII4s",data)
    require((magic,version,length,tag)==(b"MGB\0",1,len(data),b"JSON"),"MGB header")
    doc=json.loads(data[20:20+n])
    require(doc["asset"]["format"]=="mandrel-binary-1","MGB format")
    size,tag=struct.unpack_from("<I4s",data,20+n)
    raw=data[28+n:]
    require(tag==b"BIN\0" and len(raw)==size and len(doc["scenes"])==1,"embedded single scene")
    require(not any(k in doc for k in ("extensionsUsed","skins","animations")),"static assets only")
    require(all(m.get("alphaMode","OPAQUE")=="OPAQUE" for m in doc.get("materials",[])),"transparent layers")
    def read(i,kind,fmt):
        acc=doc["accessors"][i]
        require(acc["type"]==kind and "sparse" not in acc and acc["componentType"]=={"96s":0x4d51,"I":5125,"H":5123}[fmt],"accessor layout")
        view=doc["bufferViews"][acc["bufferView"]]
        offset=view.get("byteOffset",0)+acc.get("byteOffset",0)
        stride=view.get("byteStride",struct.calcsize(fmt))
        require(view["buffer"]==0 and acc["count"]>0 and acc.get("byteOffset",0)+(acc["count"]-1)*stride+struct.calcsize(fmt)<=view["byteLength"],"stream length")
        rows=[struct.unpack_from("<"+fmt,raw,offset+j*stride) for j in range(acc["count"])]
        if fmt!="96s":return rows
        def scalar(b):
            q=int.from_bytes(b,"little",signed=True)
            require(q!=-(1<<255),"invalid position")
            return D(q)/D(1<<128)
        return [tuple(scalar(row[k:k+32]) for k in range(0,96,32)) for row, in rows]
    require(cam["calibrated"] and cam["lens"]["kind"]=="ortho" and all(cam[k]==0 for k in ("roll_deg","pitch_deg","yaw_deg")),"axis-aligned calibrated orthographic camera required")
    ox,oy=cam["principal_px"]
    tx,ty,_=cam["target_mm"]
    scale=cam["lens"]["px_per_mm"]
    require(scale>0,"scale")
    result={}
    boxes=[]
    for node_id in doc["scenes"][0]["nodes"]:
        node=doc["nodes"][node_id]
        require(not any(k in node for k in ("matrix","translation","rotation","scale","children","skin")),"untransformed root required")
        mesh=doc["meshes"][node["mesh"]]
        require(len(mesh["primitives"])==1 and node["name"] not in result,"unique part and primitive required")
        prim=mesh["primitives"][0]
        require(prim.get("mode",4)==4 and "targets" not in prim,"static triangle list")
        xyz=read(prim["attributes"]["POSITION"],"VEC3","96s")
        indices=prim["indices"]
        ids=[i for i, in read(indices,"SCALAR","H" if doc["accessors"][indices]["componentType"]==5123 else "I")]
        require(len(ids)%3==0 and min(ids)>=0 and max(ids)<len(xyz),"indices")
        zs={z for _,_,z in xyz}
        require(len(zs)==2,"two cap planes required")
        xy=[(ox+(D(x)*1000-tx)*scale,oy-(D(y)*1000-ty)*scale) for x,y,z in xyz]
        caps=[{xy[i] for i,p in enumerate(xyz) if p[2]==z} for z in sorted(zs)]
        require(caps[0]==caps[1],"unpaired cap projections")
        x,y=zip(*xy)
        box=(min(x),min(y),max(x),max(y))
        require(all(box[2]<b[0] or box[3]<b[1] or b[2]<box[0] or b[3]<box[1] for b in boxes),"possible occlusion")
        boxes.append(box)
        all_edges=Counter()
        front=Counter()
        for i in range(0,len(ids),3):
            tri=ids[i:i+3]
            require(len(set(tri))==3,"degenerate triangle")
            all_edges.update(edges(tri))
            if all(xyz[k][2]==max(zs) for k in tri):
                front.update(edges(tri))
        require(all(n==1 and all_edges[b,a]==1 for (a,b),n in all_edges.items()),"not a closed oriented mesh")
        rim=[(a,b) for a,b in front if (b,a) not in front]
        nxt=dict(rim)
        require(len(nxt)==len(rim) and set(nxt)==set(nxt.values()),"ambiguous ring")
        rings=[]
        while nxt:
            start=v=min(nxt)
            ring=[]
            while True:
                ring.append(xy[v])
                v=nxt.pop(v)
                if v==start:
                    break
            area=sum(cross(a,b) for a,b in edges(ring))
            require(area!=0,"degenerate ring")
            rings.append(("outer" if area<0 else "hole",ring))
        require(rings,"missing front cap")
        result[node["name"]]=rings
    return result

def evaluate(contract,asset):
    task=json.loads(contract.read_bytes(),parse_float=D)
    view=task["view"]
    limit=D(task["limit_px"])
    require(0<limit<=D(".5") and task["scope"]=="full_scene","scope or limit")
    rings=extract(asset,view["camera"])
    rows=[]
    for name,line in view["lines"].items():
        if not line["required"]:
            continue
        require(line["locked"] and line["closed"] and coordinate(line["approximation_px"])==0,"only locked exact polygons")
        candidates=rings.get(line["part"],[])
        matching=[i for i,(role,_) in enumerate(candidates) if role==line["role"]]
        if not matching:
            return dict(status="fail",missing=name)
        require(len(matching)==1,"ambiguous ring correspondence")
        model=candidates.pop(matching[0])[1]
        target=[tuple(map(coordinate,p)) for p in line["points_px"]]
        rows.append(dict(id=name,to_target=bounds(model,target),to_model=bounds(target,model)))
    if any(rings.values()):
        return dict(status="fail",extra=[k for k,v in rings.items() if v])
    require(rows,"no required outlines")
    directions=[r[k] for r in rows for k in ("to_target","to_model")]
    lo,hi=[max(d[i] for d in directions) for i in (0,1)]
    return dict(scope="orthographic cap outlines",status="pass" if hi<=limit else "fail" if lo>limit else "inconclusive",
                lower=lo,upper=hi,limit=limit,rows=rows,independent_holdout="pending")

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("contract",type=Path)
    parser.add_argument("asset",type=Path)
    args=parser.parse_args()
    try:
        result=evaluate(args.contract,args.asset)
    except (ValueError,KeyError,ArithmeticError,IndexError,TypeError,struct.error,OSError) as error:
        result=dict(status="inconclusive",reason=str(error))
    print(json.dumps(result,default=str))
    raise SystemExit({"pass":0,"fail":1,"inconclusive":2}[result["status"]])
