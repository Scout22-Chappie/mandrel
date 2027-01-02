struct Node {
    Wide3 lower; uint skip;
    Wide3 upper; uint first;
    uint count; uint3 reserved;
};
struct Primitive {
    Wide3 p; uint part;
    Wide3 b; uint face;
    Wide3 c; uint transparent;
};
struct PackedFace {
    Wide4 posU[3];
    Wide4 normalV[3];
    Wide4 tangent[3];
    Wide3 bend; uint part;
    uint firstCrease; uint creaseCount;
    Wide grip; Wide curvature;
    Wide brightCut;
    uint recess;
    Wide2 yarn[3];
    Wide3 gradU,gradV,du,dv,geometric;
    uint2 texel;
};
struct PackedCrease {Wide3 origin; Wide bend; Wide3 delta; Wide inverseLength2;};
struct PackedHighNormals {Wide3 n[3];};
struct Program {
    Wide4 baseMetal;
    Wide4 emissionRough;
    Wide4 finish;
    Wide4 patina;
    Wide oxide; Wide cage; uint seed; uint letters;
    Wide4 centerHeight;
    Wide4 rightDepth;
    Wide4 upRadius;
    Wide4 ink;
    Wide4 substrate;
    Wide substrateRough; Wide parity; int repeats; uint marks;
    Wide4 graduation;
    Wide4 markInk;
    uint majorEvery;
    uint labels;
    uint selfAoOnly;
    uint lowRoot;
    Wide4 flow;
    Wide2 coat;
};
cbuffer Settings : register(b0) {
    uint size; uint seed; uint samples; uint highRoot;
    Wide raw_maxDistance; Wide raw_aoRadius; Wide raw_edgeWidth; Wide raw_epsilon;
    Wide raw_minY; Wide raw_extentY; uint startY; uint padding;
    uint maxCode; uint reservedCode;
};
StructuredBuffer<PackedFace> faces : register(t0);
Texture2D<uint> addresses : register(t1);
StructuredBuffer<Node> nodes : register(t2);
StructuredBuffer<Primitive> primitives : register(t3);
StructuredBuffer<PackedHighNormals> highNormals : register(t4);
StructuredBuffer<Program> programs : register(t5);
StructuredBuffer<PackedCrease> creases : register(t7);
struct Lettering {uint spans[32];uint glyphs[192];};
StructuredBuffer<Lettering> lettering:register(t6);
StructuredBuffer<Matrix> worldToLocal:register(t8);
RWTexture2D<uint4> baseOut : register(u0);
RWTexture2D<uint4> normalOut : register(u1);
RWTexture2D<uint4> ormOut : register(u2);
RWTexture2D<uint4> emissionOut : register(u3);
RWTexture2D<uint4> geometryOut : register(u4);
RWTexture2D<uint> coverageOut : register(u5);
#ifdef FLOW_MAP
RWTexture2D<uint4> flowOut : register(u6);
#endif
int2 cornerUV(PackedFace face,uint k){
    return int2(phase30(face.posU[k].w),phase30(face.normalV[k].w));
}
struct AtlasSample {uint2 height; G3 flow;G4 base,normal,orm,emission,geometry;};
