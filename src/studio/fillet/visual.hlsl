// One orthographic sample, nine diagnostic planes. The scan converter carries
// the barycentric basis in its three affine slots. All shading uses the same
// frontmost span; no wire or heat overlay can show through another triangle.
uint packRGB(uint3 rgb) {
    return rgb.x | (rgb.y<<8) | (rgb.z<<16) | 0xff000000u;
}
uint heat(int v) {
    int x=(v*1020+8192)>>14;
    return packRGB(uint3(clamp(x-510,0,255),clamp(510-abs(x-510),0,255),clamp(510-x,0,255)));
}
uint displayHDR(uint radiance) {
    // Linear Q8.24 -> Reinhard -> gamma 2.
    uint x=radiance>>12;
    uint y=(x*4096u)/(4096u+x);
    return (root(y*65025u)+32u)>>6;
}
uint conductor(int3 r,uint nv) {
    // The first nonzero GGX atlas level is roughness 3/40. Integrate the
    // Smith visibility and Schlick split sum with a cool polished metal F0.
    uint4 lut=integralCode(min(nv,16384u)<<16,80530637u);
    uint3 factor=productShift(uint3(14763950u,15267267u,15938355u),lut.x,24u)+lut.y;
    uint3 c=productShift(panoramaCode(r,1u),factor,24u);
    return packRGB(uint3(displayHDR(c.x),displayHDR(c.y),displayHDR(c.z)));
}
[numthreads(64,1,1)]
void fillet(uint3 tid:SV_DispatchThreadID) {
    uint w,height;clay.GetDimensions(w,height);
    if(tid.x>=w)return;
    uint2 row=uint2(0,height/3u);
    uint offset;uint2 best;
    uint winner=nearestSpan(tid.xy,w,offset,best);
    uint base=0,wire=0,world=0,zebra=0,metal=0;
    uint curvature=0,radial=0,delta=0,deviation=0;
    if(winner!=0u){
        Span s=spans[winner];
        uint start=s.limits.w;
        int4 edgeData=light[start];
        int3 weights=int3(eval64(s.nx,offset).y,eval64(s.ny,offset).y,eval64(s.nz,offset).y);
        int3 bary=(weights+8192)>>14;
        int3 normalSum=0;
        int4 metrics=0;
        [unroll] for(uint k=0u;k<3u;k++){
            normalSum+=light[start+1u+k].xyz*bary[k];
            metrics+=light[start+4u+k]*bary[k];
        }
        int3 v=(normalSum+8192)>>14;
        uint len=root(uint(v.x*v.x+v.y*v.y+v.z*v.z));
        if(len==0u){
            base=world=zebra=metal=0xffff00ffu;
        }else{
            int3 signs=v>>31;
            int3 n=(int3(uint3(abs(v))*16384u/len)^signs)-signs;
            world=packRGB(uint3(clamp(((n+16384)*255+16384)>>15,0,255)));
            int3 view=int3(dot14(n,light[2].xyz),dot14(n,light[3].xyz),dot14(n,light[4].xyz));
            base=shade(view);
            int3 r=((view*(2*view.z)+8192)>>14)-int3(0,0,16384);
            // Alternating tilted strips in the reflected environment, not UV stripes.
            int stripe=dot14(r,int3(14654,7327,0));
            zebra=(stripe&2048)!=0?0xffedeff4u:0xff1a1512u;
            metal=conductor(r,uint(abs(view.z)));
        }
        wire=any(weights<=edgeData.xyz)?0xff251808u:base;
        metrics=(metrics+8192)>>14;
        if(edgeData.w!=0){
            curvature=heat(metrics.x);radial=heat(metrics.y);
            deviation=heat(metrics.z);delta=heat(metrics.w);
        }else{
            curvature=radial=deviation=delta=0xff35302cu;
        }
    }
    clay[tid.xy]=base;clay[tid.xy+row]=wire;clay[tid.xy+2u*row]=world;
    mask[tid.xy]=zebra;mask[tid.xy+row]=metal;
    depth[tid.xy]=curvature;depth[tid.xy+row]=radial;
    part[tid.xy]=deviation;part[tid.xy+row]=delta;
}
