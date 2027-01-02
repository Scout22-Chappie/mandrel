// One thread per sample, at the same 2x2 grid as texture integration.
// Edge coefficients include the top-left bias and tile-origin offset.
struct Candidate { int3 a; int3 b; int3 c; uint face; };
StructuredBuffer<uint2> tiles : register(t0);
StructuredBuffer<Candidate> candidates : register(t1);
RWTexture2D<uint> outputID : register(u0);
int evaluate(int3 lineEq,int2 local) {
    return lineEq.x*local.x+lineEq.y*local.y+lineEq.z;
}
[numthreads(16,16,1)]
void address(uint3 pixel:SV_DispatchThreadID,uint3 block:SV_GroupID,uint3 lane:SV_GroupThreadID){
    uint w,h;outputID.GetDimensions(w,h);
    if(pixel.x>=w || pixel.y>=h)return;
    uint2 range=tiles[block.x+block.y*((w+15u)>>4)];
    uint id=0;
    [loop] for(uint i=range.x;i<range.y;++i){
        Candidate tri=candidates[i];
        if((evaluate(tri.a,lane.xy)|evaluate(tri.b,lane.xy)|evaluate(tri.c,lane.xy))>=0)
            id=tri.face;
    }
    outputID[pixel.xy]=id;
}
