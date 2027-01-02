"""Native procedural development corpus. These are not independent holdouts.
Geometry uses metres. The generator writes no meshes, pixels or model scores.
"""
import rational_math as math
import exact_json as json
from fractions import Fraction as R
from pathlib import Path
import random
from hashlib import sha256

FAMILIES={
    "industrial":["coupling","pulley","nozzle"],
    "product":["carafe","mouse","diffuser"],
    "figure":["striding","reaching","sitting"],
    "creature":["ray","beetle","crawler"],
    "flexible":["skirt","cowl","braid"],
    "interior":["bench","archway","shelving"],
    "assembly":["roller","gantry","tripod"],
    "stylized":["bud","spiral","lantern"],
}
def project(family,name,condition,seed):
    rng=random.Random(seed)
    phase=R((rng.getrandbits(27)<<26)+rng.getrandbits(26),1<<53)
    parts=[]
    def add(tag,shape,xyz,slot=0,angle=(0,0,0)):
        parts.append(dict(part_id=tag,material=["coat","trim","shadow"][slot],
                          translate=xyz,rotate_deg=angle,shape=shape))
    def form(tag,pos,size,profile,slot=0,angle=(0,0,0),twist=0):
        x,y,z=size
        sections=[]
        for i,station in enumerate(profile):
            v=R(i,len(profile)-1)
            a,b,dx,dz=station if isinstance(station,tuple) else (station,station,0,0)
            sections.append(dict(y=(v-R("0.5"))*y,size=[a*x,b*z],radius=R("0.43")*min(a*x,b*z),
                                 center=[dx*x,dz*z],twist_deg=twist*v))
        add(tag,dict(type="loft",sections=sections,segments=5,steps=5),pos,slot,angle)
    def spun(tag,profile,slot=0,pos=(0,0,0),angle=(0,0,0)):
        add(tag,dict(type="lathe",profile=[dict(r=r,y=y) for r,y in profile],segments=80),pos,slot,angle)
    def beam(tag,p,s,slot=0,angle=(0,0,0)):
        add(tag,dict(type="box",size=s,bevel=dict(radius=min(s)*R("0.12"),segments=5)),p,slot,angle)
    def wire(tag,points,r,slot=1):
        direction=[b-a for a,b in zip(points[0],points[1])]
        i=min(range(3),key=lambda i:abs(direction[i]))
        up=[0,0,0]
        up[(i+1)%3]=direction[(i+2)%3]
        up[(i+2)%3]=-direction[(i+1)%3]
        length=math.hypot(*up)
        add(tag,dict(type="sweep",section=dict(type="circle",radius=r,segments=24),
            path=[dict(at=p,fillet=0 if i in (0,len(points)-1) else r*R("2.5")) for i,p in enumerate(points)],
            up=[v/length for v in up],bend_segments=10),(0,0,0),slot)
    bulb=[R("0.18"),R("0.70"),R("0.95"),1,R("0.89"),R("0.61"),R("0.18")]
    if family=="industrial":
        rims={
            "coupling":[(R(".10"),-R(".16")),(R(".17"),-R(".16")),(R(".18"),-R(".15")),(R(".18"),-R(".11")),(R(".135"),-R(".10")),(R(".135"),R(".10")),(R(".18"),R(".11")),(R(".18"),R(".15")),(R(".17"),R(".16")),(R(".10"),R(".16"))],
            "pulley":[(R(".042"),-R(".06")),(R(".19"),-R(".06")),(R(".205"),-R(".05")),(R(".205"),-R(".033")),(R(".162"),-R(".018")),(R(".162"),R(".018")),(R(".205"),R(".033")),(R(".205"),R(".05")),(R(".19"),R(".06")),(R(".042"),R(".06"))],
            "nozzle":[(R(".025"),-R(".19")),(R(".038"),-R(".19")),(R(".097"),-R(".04")),(R(".117"),-R(".02")),(R(".117"),R(".07")),(R(".152"),R(".10")),(R(".152"),R(".15")),(R(".125"),R(".18")),(R(".094"),R(".18")),(R(".094"),-R(".002"))]}
        rot=(58,0,0)
        spun("machining",rims[name],0,angle=rot)
        inner=min(p[0] for p in rims[name])
        spun("liner",[(inner*R(".76"),-R(".087")),(inner*R(".96"),-R(".087")),(inner*R(".96"),R(".087")),(inner*R(".76"),R(".087"))],1,angle=rot)
        if name=="coupling":
            for i in range(12):
                a=i*math.pi/6
                beam(f"key{i}",(R(".147")*math.cos(a),-R(".125")*math.sin(a),R(".078")*math.sin(a)),(R(".032"),R(".144"),R(".018")),1,(58,0,math.degrees(a)))
    elif family=="product":
        if name=="carafe":
            form("body",(0,0,0),(R(".28"),R(".46"),R(".23")),[R(".84"),1,R(".98"),R(".8"),R(".46"),R(".40"),R(".52")],twist=15)
            wire("handle",[(R(".09"),-R(".10"),0),(R(".21"),-R(".10"),0),(R(".21"),R(".13"),0),(R(".06"),R(".13"),0)],R(".014"))
        elif name=="mouse":
            form("dome",(0,R(".033"),0),(R(".18"),R(".09"),R(".27")),[R(".91"),1,R(".96"),(R(".8"),R(".76"),0,-R(".08")),(R(".51"),R(".4"),0,-R(".13")),(R(".13"),R(".11"),0,-R(".16"))])
            form("base",(0,-R(".021"),0),(R(".18"),R(".017"),R(".27")),[R(".91"),1,R(".98")],2)
            spun("wheel",[(R(".005"),-R(".009")),(R(".017"),-R(".009")),(R(".017"),R(".009")),(R(".005"),R(".009"))],1,(0,R(".059"),R(".066")),(0,0,90))
        else:
            form("vessel",(0,0,0),(R(".24"),R(".31"),R(".24")),[R(".62"),R(".9"),1,R(".97"),R(".84"),R(".68")],twist=-30)
            for i in range(5):
                wire(f"reed{i}",[(R(".02")*(i-2),R(".13"),R(".01")*i),(R(".066")*(i-2),R(".46")+R(".022")*math.cos(i),R(".01")*i)],R(".003"))
    elif family=="figure":
        form("coat",(0,R(".16"),0),(R(".33"),R(".48"),R(".21")),[R(".86"),R(".75"),R(".79"),R(".9"),1,R(".52")])
        form("head",(0,R(".525"),0),(R(".205"),R(".235"),R(".20")),bulb,1)
        form("visor",(0,R(".548"),R(".084")),(R(".18"),R(".075"),R(".07")),[R(".68"),R(".97"),1,R(".97"),R(".68")],2)
        for side in [-1,1]:
            angle={"striding":side*23,"reaching":0,"sitting":-80}[name]
            upper={"striding":-side*25,"reaching":-132 if side>0 else 5,"sitting":-48}[name]
            sx=R(".081")*side
            def limb(tag,root,theta,length,width,slot):
                t=math.radians(theta);v=(0,-math.cos(t)*length,-math.sin(t)*length)
                form(tag+str(side),tuple(a+R(b,2) for a,b in zip(root,v)),(width,length,width),[R(".71"),R(".86"),1,R(".94"),R(".72")],slot,(theta,0,0))
                return tuple(a+b for a,b in zip(root,v))
            knee=limb("thigh",(sx,-R(".03"),0),angle,R(".27"),R(".135"),2)
            foot=limb("shin",knee,0 if name=="sitting" else angle*R(".7"),R(".28"),R(".109"),0)
            form("boot"+str(side),(sx,foot[1],foot[2]+R(".027")),(R(".117"),R(".1"),R(".19")),[R(".87"),1,R(".98"),R(".54")],2)
            elbow=limb("arm",(R(".19")*side,R(".30"),0),upper,R(".23"),R(".102"),0)
            palm=limb("forearm",elbow,upper-17,R(".20"),R(".087"),1)
            form("glove"+str(side),palm,(R(".092"),R(".126"),R(".084")),bulb,2)
    elif family=="creature":
        form("thorax",(0,0,0),(R(".29"),R(".18"),R(".5")),bulb)
        for s in [-1,1]:
            if name=="ray":
                form("fin"+str(s),(R(".284")*s,0,0),(R(".064"),R(".45"),R(".35")),[R(".15"),R(".31"),R(".57"),R(".76"),R(".91"),1],1,(0,0,90*s))
            else:
                for i in range(3 if name=="beetle" else 6):
                    z=-R(".16")+i*(R(".16") if name=="beetle" else R(".064"))
                    wire(f"leg{s}_{i}",[(R(".09")*s,0,z),(R(".194")*s,R(".051"),z),(R(".286")*s,-R(".092"),z+R(".027"))],R(".011"),1)
            form("eye"+str(s),(R(".056")*s,R(".026"),R(".216")),(R(".045"),R(".057"),R(".052")),bulb,2)
        if name=="crawler":
            for i in range(5):
                form("segment"+str(i),(0,R(".07"),R(".145")-R(".073")*i),(R(".256"),R(".064"),R(".072")),bulb,2)
        if name=="ray":wire("tail",[(0,0,-R(".16")),(0,-R(".02"),-R(".48")),(R(".105"),-R(".014"),-R(".72"))],R(".012"),2)
    elif family=="flexible":
        if name=="braid":
            for j in range(3):
                stations=[]
                for i in range(25):
                    a=math.tau*(R(i,12)+R(j,3))
                    stations.append(dict(y=(i-12)*R(".025"),center=[R(".042")*math.cos(a),R(".042")*math.sin(a)],size=[R(".060"),R(".060")],radius=R(".029")))
                add(f"strand{j}",dict(type="loft",sections=stations,segments=3,steps=3),(0,0,0),j)
        else:
            for j in range(10 if name=="skirt" else 6):
                a=j*math.tau/(10 if name=="skirt" else 6)
                profile=[1,R("1.04"),R(".98"),R(".86"),R(".76"),R(".70")] if name=="skirt" else [R(".72"),R(".92"),1,R(".95"),R(".88"),R(".94"),R(".96")]
                form(f"fold{j}",(R(".109")*math.sin(a),0,R(".109")*math.cos(a)),(R(".086"),R(".34"),R(".035")) if name=="skirt" else (R(".143"),R(".26"),R(".06")),
                     [(r,1,0,(r-R(".85"))*2) for r in profile],j%2,(0,math.degrees(a),0),12)
    elif family=="interior":
        if name=="bench":
            for i in range(5):beam(f"slat{i}",(0,R(".235"),(i-2)*R(".081")),(R("1.22"),R(".045"),R(".074")))
            for s in [-1,1]:wire("support"+str(s),[(s*R(".47"),R(".21"),-R(".17")),(s*R(".47"),-R(".18"),-R(".17")),(s*R(".47"),-R(".18"),R(".17")),(s*R(".47"),R(".21"),R(".17"))],R(".024"))
        elif name=="archway":
            for s in [-1,1]:beam("pillar"+str(s),(R(".45")*s,0,0),(R(".12"),R("1.6"),R(".32")),1)
            wire("crown",[(-R(".45"),R(".8"),0),(-R(".45"),R("1.04"),0),(0,R("1.34"),0),(R(".45"),R("1.04"),0),(R(".45"),R(".8"),0)],R(".069"),0)
        else:
            for i in range(6):beam(f"shelf{i}",(0,i*R(".22"),0),(R(".92"),R(".034"),R(".31")))
            for s in [-1,1]:beam("strut"+str(s),(s*R(".48"),R(".55"),0),(R(".04"),R("1.26"),R(".34")),1)
    elif family=="assembly":
        if name=="roller":
            for j in range(4):
                spun(f"drum{j}",[(R(".021"),-R(".28")),(R(".073"),-R(".28")),(R(".081"),-R(".26")),(R(".081"),R(".26")),(R(".073"),R(".28")),(R(".021"),R(".28"))],j%2,(0,0,R(".18")*j),(0,0,90))
            for s in [-1,1]:beam("rail"+str(s),(s*R(".33"),0,R(".27")),(R(".071"),R(".1"),R(".8")),2)
        elif name=="gantry":
            for s in [-1,1]:beam(f"tower{s}",(R(".3")*s,0,0),(R(".08"),R(".72"),R(".10")))
            for y in [R(".36"),-R(".36")]:beam("beam"+str(int(y*10)),(0,y,0),(R(".81"),R(".055"),R(".14")),1)
            for i in range(3):beam(f"slide{i}",(R(".11")*i,0,R(".01")),(R(".018"),R(".58"),R(".034")),2)
        else:
            spun("hub",[(R(".019"),-R(".08")),(R(".078"),-R(".08")),(R(".09"),R(".015")),(R(".072"),R(".074")),(R(".019"),R(".074"))],1)
            for j in range(3):
                a=math.tau*j/3
                wire(f"rod{j}",[(R(".061")*math.cos(a),-R(".04"),R(".061")*math.sin(a)),(R(".32")*math.cos(a),-R(".59"),R(".32")*math.sin(a))],R(".024"),0)
    else:
        if name=="bud":
            for i in range(7):
                a=math.tau*i/7
                form(f"petal{i}",(R(".111")*math.sin(a),R(".11"),R(".111")*math.cos(a)),(R(".16"),R(".36"),R(".088")),[R(".30"),R(".56"),R(".91"),1,R(".75"),R(".28")],i%2,(0,math.degrees(a),0),33)
            wire("stem",[(0,-R(".28"),0),(0,R(".16"),0)],R(".024"),2)
        elif name=="spiral":
            for i in range(13):
                a=i*R(".61")
                beam(f"step{i}",(R(".097")*math.cos(a),R(".041")*i,R(".097")*math.sin(a)),(R(".236"),R(".031"),R(".072")),i%2,(0,-math.degrees(a),0))
        else:
            form("shade",(0,0,0),(R(".28"),R(".41"),R(".28")),[R(".51"),R(".81"),1,R(".94"),R(".86"),R(".46")],twist=65)
            for s in [-1,1]:
                spun("cap"+str(s),[(R(".028"),-R(".013")),(R(".096"),-R(".013")),(R(".096"),R(".013")),(R(".028"),R(".013"))],1,(0,R(".21")*s,0))
    colors=[[234,230,214],[97,56,29],[22,28,35]] if condition==0 else [[31,34,40],[173,113,54],[105,130,149]]
    materials=[dict(id=tag,color=c,roughness=[R(".55"),R(".28"),R(".74")][i] if not condition else [R(".14"),R(".45"),R(".69")][i],metallic=[0,R(".91"),R(".22")][i]) for i,(tag,c) in enumerate(zip(["coat","trim","shadow"],colors)) if any(p["material"]==tag for p in parts)]
    return dict(parts=parts,materials=materials,studio_yaw_deg=phase*20+condition*127)

def create(folder,seed):
    folder.mkdir(parents=True)
    cases=[]
    for i,(family,names) in enumerate(FAMILIES.items()):
        for j,name in enumerate(names):
            for condition in range(2):
                d=folder/f"{family}-{name}-{condition}"
                d.mkdir()
                spec=project(family,name,condition,seed+i*100+j)
                data=json.dumps(math.project_numbers(spec)).encode()
                (d/"source.json").write_bytes(data)
                cases.append(dict(family=family,structure=name,condition=condition,name=d.name,sha256=sha256(data).hexdigest(),seed=seed+i*100+j))
    (folder/"frozen.json").write_text(json.dumps(cases,indent=2))
if __name__=="__main__":
    import sys
    create(Path(sys.argv[1]),int(sys.argv[2]))
