uint2 skyUV(int3 d){
    [loop]while(any(d) && max(max(abs(d.x),abs(d.y)),abs(d.z))<536870912)d*=2;
    uint radius=opticalRoot(normSquare(uint3(abs(d.x),abs(d.z),0)));
    uint u=uint(polarTurn(d.xz))+UNIT30;
    int lat=polarTurn(int2(radius,d.y));
    return uint2(u,uint(536870912-lat)*2u);
}
uint4 skyBlend(uint4 a,uint4 b,uint f){
    uint4 d=max(a,b)-min(a,b);
    uint4 x=d&65535u,y=d>>16;
    uint4 t=x*(f&65535u);
    uint4 v=y*(f&65535u)+(t>>16);
    uint4 w=x*(f>>16)+(v&65535u);
    uint4 hi=y*(f>>16)+(v>>16)+(w>>16);
    uint4 delta=(hi<<1)+(w>>15&1u)+((w>>14)&1u);
    return b>=a?a+delta:a-delta;
}
Texture2D<uint4> lighting : register(t0);
// Convert Q1.31 UV into lower texel and Q1.31 phase on padded atlas rows.
uint2 addressSky(uint2 uv,uint2 bits,uint2 offset,bool wrap,out uint2 phase){
    uint2 unit=1u<<(31u-bits);
    uint2 halfStep=unit>>1;
    uint2 origin=uint2(wrap?uv.x+halfStep.x:clamp(uv.x,halfStep.x,2147483648u-halfStep.x)-halfStep.x,
                       clamp(uv.y,halfStep.y,2147483648u-halfStep.y)-halfStep.y);
    phase=(origin&(unit-1u))<<bits;
    return offset+(origin>>(31u-bits));
}
uint4 atSky(uint2 p,uint2 d){
    int3 a=int3(p,0),b=int3(min(p+1u,uint2(1025,1663)),0);
    uint4 u=skyBlend(lighting.Load(a),lighting.Load(int3(b.x,a.y,0)),d.x);
    uint4 v=skyBlend(lighting.Load(int3(a.x,b.y,0)),lighting.Load(b),d.x);
    return skyBlend(u,v,d.y);
}
uint3 panoramaCode(int3 dir,uint level){
    uint bits=10u-min(2u,level);
    uint start=level==0?0u:level==1?512u:768u+128u*(level-2u);
    uint2 phase;
    uint2 p=addressSky(skyUV(dir),uint2(bits,bits-1u),uint2(0,start),true,phase);
    return atSky(p,phase).rgb;
}
uint4 integralCode(uint nv,uint rough){
    uint2 phase;
    uint2 p=addressSky(uint2(nv,rough)<<1,uint2(8,7),uint2(1,1536),false,phase);
    return atSky(p,phase);
}
