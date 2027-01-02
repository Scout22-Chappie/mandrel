// Linear values in Q1.31. Search the exact inverse sRGB half-code
// boundaries. This avoids pow, intermediate quantization to UNORM and
// device-specific transfer rounding. 8 and 16 bits use the same search.
StructuredBuffer<uint> srgbStart : register(t12);
uint displayCode(uint v,uint maximum){
    uint code=0;
    [loop]for(uint bit=(maximum+1u)>>1;bit!=0;bit>>=1){
        uint next=code|bit;
        if(v>=srgbStart[next])code=next;
    }
    return code;
}
uint linearCode(uint v,uint maximum){
    // maximum <= 65535. Exact 48-bit product, nearest, ties to even.
    uint lo=(v&65535u)*maximum;
    uint hi=(v>>16)*maximum+(lo>>16);
    uint code=hi>>15;
    uint tail=((hi&32767u)<<16)|(lo&65535u);
    return code+uint(tail>0x40000000u || (tail==0x40000000u && (code&1u)!=0));
}
uint4 quantizeLinear(uint4 v,uint maximum){
    return uint4(linearCode(v.x,maximum),linearCode(v.y,maximum),linearCode(v.z,maximum),linearCode(v.w,maximum));
}
uint4 quantizeDisplay(uint4 v,uint maximum){
    return uint4(displayCode(v.x,maximum),displayCode(v.y,maximum),displayCode(v.z,maximum),linearCode(v.w,maximum));
}
