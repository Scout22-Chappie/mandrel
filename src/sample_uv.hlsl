// UVs in [0,1]. Convert the Q127.128 wire value once, without
// passing through a normalized texture or a reduced-precision register.
int phase30(Wide v){
    return int((v.whole.x<<30)+(v.fracWords.w>>2)+((v.fracWords.w>>1)&1u));
}
uint2 sampleUV(uint2 pixel,uint lane,bool full,uint size){
    uint2 sub=4u*pixel+(full?2u:2u*uint2(lane&1u,lane>>1)+1u);
    uint2 den=uint2(8u*size,0);
    return uint2(fraction31(uint2(sub.x,0),den),fraction31(uint2(sub.y,0),den));
}
uint2 positiveArea(uint2 v,bool flip){
    if(flip)v=subWide(0,v);
    return int(v.y)<0?0u:v;
}
uint3 footprintWeights(int2 a,int2 b,int2 c,int2 p){
    // The sample mask follows snapped edges. For interpolation project
    // negative weights onto the simplex and renormalize, as before.
    uint2 area=edgeAt(a,b,c);
    bool flip=int(area.y)<0;
    uint2 x=positiveArea(edgeAt(b,c,p),flip);
    uint2 y=positiveArea(edgeAt(c,a,p),flip);
    uint2 z=positiveArea(edgeAt(a,b,p),flip);
    return baryCodes(x,y,z);
}
