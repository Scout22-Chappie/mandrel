// Image samples are premultiplied in Q127.128 before upload. Q8.56
// covers all linear channels including illumination gain up to 203/3.
// The fractional texture address is Q0.32, modulo one full repeat.
StructuredBuffer<Wide4> graphData : register(t13);
struct ImageCode {uint4 lo,hi;};
uint4 highProduct(uint4 a,uint4 b){
    uint4 x=a&65535u,y=b&65535u;
    uint4 v=(a>>16)*y+((x*y)>>16);
    uint4 w=x*(b>>16)+(v&65535u);
    return (a>>16)*(b>>16)+(v>>16)+(w>>16);
}
uint2 channelCode(Wide a){
    uint lo=(a.fracWords.w<<24)|(a.fracWords.z>>8);
    uint hi=(a.whole.x<<24)|(a.fracWords.w>>8);
    uint tail=a.fracWords.z&255u;
    bool up=tail>128u||(tail==128u&&((lo&1u)!=0u||any(a.fracWords.xy)));
    uint rounded=lo+uint(up);
    return uint2(rounded,hi+uint(rounded<lo));
}
ImageCode graphRead(uint3 img,uint2 p){
    Wide4 c=graphData[img.x+(p.y%img.z)*img.y+p.x%img.y];
    uint2 r=channelCode(c.x),g=channelCode(c.y),b=channelCode(c.z),a=channelCode(c.w);
    ImageCode result;
    result.lo=uint4(r.x,g.x,b.x,a.x);
    result.hi=uint4(r.y,g.y,b.y,a.y);
    return result;
}
ImageCode mixPixel(ImageCode a,ImageCode b,uint phase){
    // Work with the unsigned magnitude of the signed 64-bit difference.
    bool4 down=(a.hi>b.hi)||((a.hi==b.hi)&&(a.lo>b.lo));
    uint4 x=down?a.lo-b.lo:b.lo-a.lo;
    uint4 y=down?a.hi-b.hi-uint4(a.lo<b.lo):b.hi-a.hi-uint4(b.lo<a.lo);
    uint4 t=highProduct(x,phase);
    uint4 lo=t+y*phase,hi=highProduct(y,phase)+uint4(lo<t);
    uint4 tail=x*phase;
    uint4 up=uint4((tail>0x80000000u)||((tail==0x80000000u)&&(((lo^a.lo)&1u)!=0u)));
    hi+=uint4(lo+up<lo);lo+=up;
    ImageCode result;
    result.lo=down?a.lo-lo:a.lo+lo;
    result.hi=down?a.hi-hi-uint4(a.lo<lo):a.hi+hi+uint4(result.lo<a.lo);
    return result;
}
ImageCode graphBilinearCode(uint3 img,uint2 uv){
    uint2 sub=uv*img.yz;
    uint2 at=highProduct(uint4(uv,0,0),uint4(img.yz,0,0)).xy+img.yz-uint2(sub<0x80000000u);
    uint2 w=sub-0x80000000u;
    ImageCode a=mixPixel(graphRead(img,at),graphRead(img,at+uint2(1,0)),w.x);
    ImageCode b=mixPixel(graphRead(img,at+uint2(0,1)),graphRead(img,at+1),w.x);
    return mixPixel(a,b,w.y);
}
