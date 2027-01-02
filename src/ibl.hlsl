// Linear radiance and the BRDF integral use unsigned Q8.24. The sampling
// kernels depend on polar angle and roughness, never on the input sky.
// Normalized convolution weights in a row sum to exactly 2^32.
StructuredBuffer<uint4> sky : register(t0);
StructuredBuffer<uint4> directions : register(t1);
StructuredBuffer<uint2> visibility : register(t2);
RWTexture2D<uint4> integrated : register(u0);
static const uint ONE = 1u<<24;

// Exact high and low words of four unsigned products.
uint4 product(uint4 a, uint4 b, out uint4 lo) {
    uint4 a0=a&65535u, a1=a>>16, b0=b&65535u, b1=b>>16;
    uint4 u=a0*b0;
    uint4 v=a1*b0+(u>>16);
    uint4 w=a0*b1+(v&65535u);
    lo=(u&65535u)|(w<<16);
    return a1*b1+(v>>16)+(w>>16);
}
uint4 blend(uint4 a,uint4 b,uint f) {
    uint4 lo;
    uint4 hi=product(max(a,b)-min(a,b),f,lo);
    uint4 step=hi+uint4(lo>=0x80000000u);
    return b>=a ? a+step : a-step;
}
uint4 levelSample(uint u,uint v,uint level) {
    uint w=1024u>>level,h=max(1u,w>>1);
    uint start=(2097152u-(2097152u>>(2u*level)))/3u;
    // Half texel offset. Longitude wraps and latitude clamps at the poles.
    uint x=(u>>level)-(1u<<21);
    uint y=max(v>>(1u+min(level,9u)),1u<<21)-(1u<<21);
    uint x0=(x>>22)&(w-1u),x1=(x0+1u)&(w-1u);
    uint y0=start+(y>>22)*w,y1=min(y0+w,start+(h-1u)*w);
    return blend(blend(sky[y0+x0],sky[y0+x1],x<<10),
                 blend(sky[y1+x0],sky[y1+x1],x<<10),y<<10);
}
uint4 fetch(uint u,uint v,uint mip) {
    uint level=mip>>24;
    uint4 a=levelSample(u,v,level);
    if((mip&0xffffffu)==0u)return a;
    return blend(a,levelSample(u,v,level+1u),mip<<8);
}
uint mul24(uint a,uint b){
    uint4 lo;
    uint hi=product(a,b,lo).x;
    return (hi<<8)+(lo.x>>24)+((lo.x>>23)&1u);
}
uint4 splitSum(uint x,uint y){
    uint4 sumLo=128u,sumHi=0u;
    [loop] for(uint i=0;i<256;++i){
        uint2 sampleData=visibility[(y*256u+x)*256u+i];
        if(sampleData.x==0u)continue;
        uint u=ONE-sampleData.y;
        uint u2=mul24(u,u);
        uint f=mul24(mul24(u2,u2),u);
        uint4 fr=uint4(ONE-f,f,ONE,mul24(mul24(sampleData.y,f),u));
        uint4 lo;
        uint4 hi=product(fr,sampleData.x,lo);
        uint4 value=(hi<<8)+(lo>>24)+((lo>>23)&1u);
        sumLo+=value;
        sumHi+=uint4(sumLo<value);
    }
    return (sumHi<<24)|(sumLo>>8);
}
[numthreads(8,8,1)]
void integrate(uint3 id:SV_DispatchThreadID){
    uint w=1024u>>min(id.z,2u);
    if(id.x>=w+2u || id.y>=w/2u)return;
    uint y=id.z==0?0:id.z==1?512:768+128*(id.z-2);
    uint2 dst=uint2(id.x,id.y+y);
    uint col=(id.x+w-1u)&(w-1u);
    if(id.z==0){ integrated[dst]=sky[id.y*1024u+col];return; }
    if(id.z==8){ integrated[dst]=splitSum(col,id.y);return; }
    uint phase=(col*2u+1u)<<(21u+min(id.z,2u));
    uint4 sumLo=0x80000000u,sumHi=0u;
    [loop] for(uint i=0;i<256u;++i){
        uint4 tap=directions[(id.y+y-512u)*256u+i];
        if(tap.w==0u)continue;
        uint4 lo;
        sumHi+=product(fetch(phase+tap.x,tap.y,tap.z),tap.w,lo);
        sumLo+=lo;
        sumHi+=uint4(sumLo<lo);
    }
    integrated[dst]=sumHi;
}
