Texture2D<uint> samples : register(t0);

StructuredBuffer<uint4> transfer : register(t1);
RWTexture2D<uint4> resolved : register(u0);

uint2 accumulate(uint2 sum, uint code) {
    uint2 x=transfer[code].xy;
    uint low=sum.x+x.x;
    return uint2(low,sum.y+x.y+uint(low<sum.x));
}
uint encode(uint2 sum) {
    uint code=0;
    [unroll] for(uint bit=128;bit>0;bit>>=1) {
        uint2 bound=transfer[code|bit].zw;
        if(sum.y>bound.y || (sum.y==bound.y && sum.x>=bound.x)) code|=bit;
    }
    return code;
}
[numthreads(8,8,1)]
void resolve_msaa(uint3 id : SV_DispatchThreadID) {
    uint w,h,sw,sh;
    resolved.GetDimensions(w,h);
    if (id.x>=w || id.y>=h) return;
    samples.GetDimensions(sw,sh);
    if(sw==w){
        uint word=samples.Load(int3(id.xy,0));
        resolved[id.xy]=(word>>uint4(0,8,16,24))&255;
        return;
    }
    uint shift=uint(sw!=2*w);

    uint scale=1u<<shift;
    uint2 red=0,green=0,blue=0;
    uint alpha=0;
    [loop] for(uint j=0;j<scale;j++) [loop] for(uint i=0;i<scale;i++){
        uint2 q=id.xy*scale+uint2(i,j);
        [unroll] for(uint lane=0;lane<4;++lane){
            uint word=samples.Load(int3(q*2+uint2(lane&1,lane>>1),0));
            uint4 v=(word>>uint4(0,8,16,24))&255;

            red=accumulate(red,v.r);
            green=accumulate(green,v.g);
            blue=accumulate(blue,v.b);
            alpha+=v.a;
        }
    }
    uint bits=2+shift*2;
    uint a=(alpha+(1u<<(bits-1))-1+((alpha>>bits)&1))>>bits;
    resolved[id.xy]=uint4(encode(red),encode(green),encode(blue),a);
}
