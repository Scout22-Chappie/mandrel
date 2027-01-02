// Global pixel columns and Q3.60 affine attributes on covered scanlines.
// The slope is in two's complement. lo * t fits in two 32-bit limbs.
struct Span { uint4 limits; uint4 z; uint4 nx; uint4 ny; uint4 nz; };
StructuredBuffer<uint2> blocks : register(t0);
StructuredBuffer<uint> refs : register(t1);
StructuredBuffer<Span> spans : register(t2);
StructuredBuffer<int4> light : register(t3);
RWTexture2D<uint> clay : register(u0);
RWTexture2D<uint> mask : register(u1);
RWTexture2D<uint> depth : register(u2);
RWTexture2D<uint> part : register(u3);
uint2 eval64(uint4 v, uint t) {
    uint a=(v.x&65535)+(v.z&65535)*t;
    uint b=(v.x>>16)+(v.z>>16)*t+(a>>16);
    return uint2((a&65535)|(b<<16),v.y+v.w*t+(b>>16));
}
uint root(uint a) {
    uint n=0;
    [unroll] for(uint bit=32768;bit!=0;bit>>=1) {
        uint candidate=n|bit;
        if(candidate*candidate<=a)n=candidate;
    }
    return n;
}
// Photometric factors in Q14. Unit normals are scaled before squaring.
int dot14(int3 a,int3 b) {
    return (a.x*b.x+a.y*b.y+a.z*b.z+8192)>>14;
}
uint channel(uint soft,uint factor) {
    uint e=(soft*factor+8192)>>14;
    return min(255u,(root(e*65025u)+64)>>7);
}
uint unit14(int v) {
    uint mask=uint(v>>31);
    return min(uint(v)&~mask,16384u);
}
uint shade(int3 v) {
    uint3 signs=uint3(v>>31);
    uint3 size=(uint3(v)^signs)-signs;
    uint high=max(max(size.x,size.y),size.z);
    if(high==0) return 0;
    [loop] while(high>32767){size>>=1;high>>=1;}
    uint len=root(size.x*size.x+size.y*size.y+size.z*size.z);
    int3 n=int3(((size*16384u/len)^signs)-signs);
    if(n.z<0)n=-n;
    int d=unit14(4096+((12288*dot14(n,light[0].xyz)+8192)>>14));
    int a=unit14(dot14(n,light[1].xyz));
    a=(a*a+8192)>>14;
    a=(a*a+8192)>>14;
    int spec=((((a*a+8192)>>14)*a+8192)>>14);
    uint soft=3604+((1311*n.y+8684*d+2130*spec+8192)>>14);
    return channel(soft,16384)|(channel(soft,15811)<<8)|(channel(soft,15237)<<16)|0xff000000;
}
uint nearestSpan(uint2 tid,uint w,out uint offset,out uint2 best){
    uint2 range=blocks[tid.y*((w+63)/64)+tid.x/64];
    uint winner=0;
    offset=0;
    best=uint2(0,1u<<28);
    [loop] for(uint i=range.x;i<range.y;++i){
        uint index=refs[i];
        uint4 v=spans[index].limits;
        if(tid.x<v.x || tid.x>v.y)continue;
        uint2 z=eval64(spans[index].z,tid.x+v.z);
        if(z.y<best.y || (z.y==best.y && z.x<best.x)){
            winner=index;best=z;offset=tid.x+v.z;
        }
    }
    return winner;
}
[numthreads(64,1,1)]
void main(uint3 tid:SV_DispatchThreadID){
    uint w,h;clay.GetDimensions(w,h);
    if(tid.x>=w)return;
    uint offset;uint2 best;
    uint winner=nearestSpan(tid.xy,w,offset,best);
    uint rgba=0,covered=0,zout=0,id=0;
    if(winner!=0){
        Span s=spans[winner];
        int3 n=int3(eval64(s.nx,offset).y,eval64(s.ny,offset).y,eval64(s.nz,offset).y);
        rgba=shade(n);
        covered=0xffffffff;
        uint code=255-(((best.y>>5)*255+4194304)>>23);
        zout=code*65793u|0xff000000;
        id=s.limits.w|0xff000000;
    }
    clay[tid.xy]=rgba;mask[tid.xy]=covered;depth[tid.xy]=zout;part[tid.xy]=id;
}
