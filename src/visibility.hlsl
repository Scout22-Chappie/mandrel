// Sample the opaque surface at pixel centres. Coordinates are snapped
// to 1/256 pixel. Determinants use signed two-word integer arithmetic.
struct Corner {
    int2 xy;
    uint2 depth,invW;
    uint2 x,y,z;
};
struct Triangle { Corner a,b,c; };
#ifndef SURFACE
StructuredBuffer<uint2> tiles : register(t0);
StructuredBuffer<uint> indices : register(t1);
StructuredBuffer<Triangle> triangles : register(t2);
#ifdef SHADOW
RWTexture2D<uint> distanceMap : register(u0);
#else
RWTexture2D<uint4> low : register(u0);
RWTexture2D<uint4> high : register(u1);
#endif
#endif
uint2 weightedWide(uint2 a,uint2 b,uint2 c,uint3 w){
    return addWide(addWide(scale31(a,w.x),scale31(b,w.y)),scale31(c,w.z));
}
uint2 signedScale31(uint2 a,uint f){
    bool neg=int(a.y)<0;
    uint2 p=scale31(neg?subWide(0,a):a,f);
    return neg?subWide(0,p):p;
}
uint2 coordinate(uint2 a,uint2 b,uint2 c,uint3 w){
    return addWide(addWide(signedScale31(a,w.x),signedScale31(b,w.y)),signedScale31(c,w.z));
}
#ifndef SURFACE
[numthreads(8,8,1)]
void visibility(uint3 id:SV_DispatchThreadID,uint3 group:SV_GroupID){
    uint w,h;
#ifdef SHADOW
    distanceMap.GetDimensions(w,h);
#else
    low.GetDimensions(w,h);
#endif
    if(id.x>=w || id.y>=h)return;
    int2 pixel=int2(id.xy*256u+128u);
    uint2 span=tiles[group.x+group.y*((w+7u)>>3)];
    uint2 depth=uint2(0,1u<<28);
    uint hit=0;uint3 bary=0;
    [loop]for(uint i=span.x;i<span.y;++i){
        uint idx=indices[i];
        Triangle t=triangles[idx];
        int2 a=t.a.xy,b=t.b.xy,c=t.c.xy;
        uint2 u=edgeAt(b,c,pixel),v=edgeAt(c,a,pixel),s=edgeAt(a,b,pixel);
        if(!covered(u,c-b)||!covered(v,a-c)||!covered(s,b-a))continue;
        uint3 f=baryCodes(u,v,s);
        uint2 z=weightedWide(t.a.depth,t.b.depth,t.c.depth,f);
        if(atLeast(z,depth))continue;
        depth=z;hit=idx;bary=f;
    }
    if(hit==0){
#ifdef SHADOW
        distanceMap[id.xy]=12u<<28;
#else
        low[id.xy]=0;high[id.xy]=0;
#endif
        return;
    }
    Triangle t=triangles[hit];
    uint3 f=baryCodes(scale31(t.a.invW,bary.x),scale31(t.b.invW,bary.y),scale31(t.c.invW,bary.z));
    uint2 x=coordinate(t.a.x,t.b.x,t.c.x,f);
#ifdef SHADOW
    distanceMap[id.xy]=(x.y<<28)+(x.x>>4)+((x.x>>3)&1u);
#else
    uint2 y=coordinate(t.a.y,t.b.y,t.c.y,f);
    uint2 z=coordinate(t.a.z,t.b.z,t.c.z,f);
    low[id.xy]=uint4(x.x,y.x,z.x,1);
    high[id.xy]=uint4(x.y,y.y,z.y,1);
#endif
}
#endif
