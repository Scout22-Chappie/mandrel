#if defined(LINEAR_MASTER) || defined(FRAME_MASTER)
// A nonzero Q31.32 magnitude always encodes as a normal binary32.
// Keep the low bits until the one round-to-nearest-even step.
uint binaryWord(uint2 x){
    uint2 a=gabs(x);
    if(!any(a))return 0;
    uint top=a.y!=0?32u+firstbithigh(a.y):firstbithigh(a.x);
    uint sig;
    if(top<=23u)sig=a.x<<(23u-top);
    else{
        uint k=top-23u;
        uint2 tail=a;
        if(k<32u){sig=(a.x>>k)|(a.y<<(32u-k));tail.x&=(1u<<k)-1u;tail.y=0;}
        else{sig=a.y>>(k-32u);tail.y&=(1u<<(k-32u))-1u;}
        uint2 mid=k>32u?uint2(0,1u<<(k-33u)):uint2(1u<<(k-1u),0);
        sig+=uint(atLeast(tail,mid)&&(any(tail!=mid)||(sig&1u)!=0u));
    }
    return (x.y&0x80000000u)|(((top+94u)<<23)+sig);
}
uint4 binaryPixel(G4 v){
    return uint4(binaryWord(v.xyz.x),binaryWord(v.xyz.y),binaryWord(v.xyz.z),binaryWord(v.w));
}
#endif

#if defined(LINEAR_MAPS) || defined(FRAME_MASTER)
// All nonzero values on the integer sampler were encoded from Q31.32.
uint2 fixedWord(uint bits){
    if((bits&0x7fffffffu)==0)return 0;
    uint sig=(bits&8388607u)|8388608u;
    int shift=int((bits>>23)&255u)-118;
    if(shift>39||shift< -23)return invalidG();
    uint2 v;
    if(shift<0)v=uint2((sig+(1u<<(-shift-1)))>>(-shift),0);
    else if(shift==0)v=uint2(sig,0);
    else if(shift<32)v=uint2(sig<<shift,sig>>(32-shift));
    else v=uint2(0,sig<<(shift-32));
    return (bits>>31)!=0?gneg(v):v;
}
G4 fixedPixel(uint4 v){return g4(g3(fixedWord(v.x),fixedWord(v.y),fixedWord(v.z)),fixedWord(v.w));}
#endif
