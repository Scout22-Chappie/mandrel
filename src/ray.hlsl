// Shear the ray onto its dominant axis. Edge products retain all 64
// fractional bits. A shared edge uses identical operands in reverse.
struct Hit {uint2 t; uint2 u,v; uint face;};
static const uint MISS=0xffffffffu;
static const uint ASSEMBLY_RAY=0;
static const uint PART_RAY=1;
static const uint HIGH_RAY=2;
uint4 opposite128(uint4 x){return graphSum(~x,uint4(1u,0,0,0));}
bool atLeast128(uint4 a,uint4 b){
    return all(a.zw==b.zw)?atLeast(a.xy,b.xy):atLeast(a.zw,b.zw);
}
uint4 fullProduct(uint2 a,uint2 b){
    bool negative=negG(a)!=negG(b);
    a=gabs(a);b=gabs(b);
    uint4 p=uint4(opticalProduct(a.x,b.x),opticalProduct(a.y,b.y));
    p=graphSum(p,uint4(0,opticalProduct(a.x,b.y),0));
    p=graphSum(p,uint4(0,opticalProduct(a.y,b.x),0));
    return negative?opposite128(p):p;
}
uint4 area128(G3 a,G3 b){
    return graphSum(fullProduct(a.x,b.y),opposite128(fullProduct(b.x,a.y)));
}
uint2 part128(uint4 a,uint4 b){
    uint word=0;
    uint4 minus=opposite128(b);
    [loop]for(int i=0;i<32;i++){
        bool carry=(a.w>>31)!=0;
        a=(a<<1)|uint4(0,a.xyz>>31);
        bool take=carry||atLeast128(a,b);
        if(take)a=graphSum(a,minus);
        word=(word<<1)|uint(take);
    }
    bool roundUp=(a.w>>31)!=0||atLeast128((a<<1)|uint4(0,a.xyz>>31),b);
    return addWide(uint2(word,0),uint2(uint(roundUp),0));
}
G3 orientRay(G3 p,uint axis){
    if(axis==0u)p=g3(p.y,p.z,p.x);
    else if(axis==1u)p=g3(p.z,p.x,p.y);
    return p;
}
G3 shearRay(G3 p,G3 shear){
    return g3(gsub(p.x,gmul(shear.x,p.z)),gsub(p.y,gmul(shear.y,p.z)),p.z);
}
bool rayInside(G3 a,G3 b,G3 c,bool cull,bool negativeZ,out uint2 u,out uint2 v){
    u=GZERO;v=GZERO;
    uint4 x=area128(b,c),y=area128(c,a),z=area128(a,b);
    bool neg=int(x.w|y.w|z.w)<0;
    if(neg){x=opposite128(x);y=opposite128(y);z=opposite128(z);}
    uint4 xy=graphSum(x,y),sum=graphSum(xy,z);
    bool inside=int(x.w|y.w|z.w)>=0&&any(sum)&&(!cull||neg!=negativeZ);
    if(inside){
        uint2 first=part128(x,sum),second=part128(xy,sum);
        u=subWide(second,first);v=subWide(GONE,second);
    }
    return inside;
}
// Clip the finite ray segment, rather than using an artificial inverse
// for a direction parallel to a slab. Divide only inside the segment.
bool slab(uint2 lo,uint2 hi,uint2 dir,inout uint2 enter,inout uint2 leave){
    if(negG(dir)){
        uint2 v=gneg(lo);lo=gneg(hi);hi=v;dir=gneg(dir);
    }
    uint2 a=gmul(dir,enter),b=gmul(dir,leave);
    bool overlap=!lessG(b,lo)&&!lessG(hi,a);
    if(overlap&&any(dir)){
        if(lessG(a,lo))enter=gdiv(lo,dir);
        if(lessG(hi,b))leave=gdiv(hi,dir);
    }
    return overlap;
}
G3 readPoint(Wide3 v){return g3(gread(v.x),gread(v.y),gread(v.z));}
Hit traceMesh(G3 origin,G3 dir,uint2 limit,uint mode,uint ownPart,uint ownFace){
    Hit hit;
    hit.t=limit;hit.u=hit.v=GZERO;hit.face=MISS;
    G3 mag=gabs(dir);
    uint axis=lessG(mag.y,mag.x)?0u:1u;
    if(lessG(gmax(mag.x,mag.y),mag.z))axis=2u;
    G3 d=orientRay(dir,axis);
    G3 shear=g2(gdiv(d.x,d.z),gdiv(d.y,d.z));
    uint2 minT=gmul(gread(raw_epsilon),uint2(429496730u,0));
    uint idx=mode==HIGH_RAY?highRoot:programs[ownPart].lowRoot;
    uint end=nodes[idx].skip;
    [loop]while(idx<end){
        Node node=nodes[idx];
        // Outward two-code margin covers endpoint rounding, the
        // segment product and the previously rounded entry parameter.
        G3 lo=gsub(gsub(readPoint(node.lower),origin),uint2(2,0));
        G3 hi=gadd(gsub(readPoint(node.upper),origin),uint2(2,0));
        uint2 enter=GZERO,leave=hit.t;
        bool valid=slab(lo.x,hi.x,dir.x,enter,leave);
        if(valid)valid=slab(lo.y,hi.y,dir.y,enter,leave);
        if(valid)valid=slab(lo.z,hi.z,dir.z,enter,leave);
        if(!valid){idx=node.skip;continue;}
        idx++;
        [loop]for(uint j=0;j<node.count;j++){
            Primitive tri=primitives[node.first+j];
            if(mode==ASSEMBLY_RAY&&tri.transparent!=0)continue;
            if(mode!=HIGH_RAY&&tri.face==ownFace)continue;
            if(mode!=ASSEMBLY_RAY&&tri.part!=ownPart)continue;
            G3 a=shearRay(orientRay(gsub(readPoint(tri.p),origin),axis),shear);
            G3 b=shearRay(orientRay(gsub(readPoint(tri.b),origin),axis),shear);
            G3 c=shearRay(orientRay(gsub(readPoint(tri.c),origin),axis),shear);
            uint2 u,v;
            if(!rayInside(a,b,c,mode==HIGH_RAY,negG(d.z),u,v))continue;
            uint2 w=gsub(GONE,gadd(u,v));
            uint2 t=gdiv(gadd(gmul(a.z,w),gadd(gmul(b.z,u),gmul(c.z,v))),d.z);
            if(lessG(minT,t)&&lessG(t,hit.t)){
                hit.t=t;hit.u=u;hit.v=v;hit.face=tri.face;
            }
        }
    }
    return hit;
}

G3 graphNormal(G3 n){return gdiv(n,glength(n));}
uint2 unitSqrt(uint2 q){
    uint2 n=uint2(q.x<<28,(q.x>>4)|(q.y<<28));
    uint r=opticalRoot(n);
    return uint2(r<<2,r>>30);
}
// The three queries traverse the same BVH. Keep one traversal body,
// retaining the individual origins, culling modes and distance bounds.
uint2 querySurface(G3 pointOnFace,G3 n,G3 normal,uint2 cage,uint face,uint part,uint key,out Hit thickness,out Hit high){
    G3 origin=gadd(pointOnFace,gmul(n,gread(raw_epsilon)));
    thickness=(Hit)0;high=(Hit)0;
    high.face=thickness.face=MISS;
    G3 up=g2(GZERO,GONE);
    if(!lessG(gabs(n.y),uint2(4209067950u,0)))up=g2(GONE,GZERO);
    G3 T=graphNormal(gcross(up,n)),B=gcross(n,T);
    uint rotation=uint(randomCode(key))<<5;
    uint mode=programs[part].selfAoOnly?PART_RAY:ASSEMBLY_RAY;
    uint2 shadow=GZERO,range=gread(raw_aoRadius);
    uint count=samples+1u+uint(any(cage));
    [loop]for(uint i=0;i<count;i++){
        G3 start=origin,L=(G3)0;
        uint query=mode;
        uint2 limit=range;
        if(i<samples){
            uint2 q=gdiv(gadd(gi(int(i)),GHALF),gi(int(samples)));
            int turn=int(((rotation+2654435770u*i)+16u)>>5);
            G3 circle=gadd(gmul(T,gfromFX(fxCos(turn))),gmul(B,gfromFX(fxSin(turn))));
            L=gadd(gmul(circle,unitSqrt(q)),gmul(n,unitSqrt(gsub(GONE,q))));
        }else if(i==samples){
            start=pointOnFace;L=gneg(n);limit=gread(raw_maxDistance);query=PART_RAY;
        }else{
            start=gadd(pointOnFace,gmul(normal,cage));L=gneg(normal);limit=gmul(gi(2),cage);query=HIGH_RAY;
        }
        Hit hit=traceMesh(start,L,limit,query,part,face);
        if(i<samples)shadow=gadd(shadow,gsub(GONE,gsmooth(GZERO,range,hit.t)));
        else if(i==samples)thickness=hit;
        else high=hit;
    }
    return gsub(GONE,gdiv(shadow,gi(int(samples))));
}
