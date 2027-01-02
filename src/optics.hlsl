// GGX distribution widths and conductor Fresnel, unsigned Q2.30.
// The Lazanyi-Schlick coefficient can exceed unity and uses Q6.26.
static const uint UNIT30=1u<<30;
uint3 productShift(uint3 a,uint3 b,uint shift){
    uint3 a0=a&65535u,b0=b&65535u;
    uint3 u=a0*b0;
    uint3 v=(a>>16)*b0+(u>>16);
    uint3 w=a0*(b>>16)+(v&65535u);
    uint3 hi=(a>>16)*(b>>16)+(v>>16)+(w>>16);
    uint3 lo=(u&65535u)|(w<<16);
    return (hi<<(32u-shift))+(lo>>shift)+((lo>>(shift-1u))&1u);
}
uint3 mul30(uint3 a,uint3 b){return productShift(a,b,30u);}
uint pow5Code(uint v){
    uint v2=mul30(v,v).x;
    return mul30(mul30(v2,v2),v).x;
}
uint3 schlickCode(uint3 f0,uint u5){
    return f0+mul30(UNIT30-f0,u5);
}
uint3 correctionCode(uint3 f0,uint metal,uint3 tint){
    // Reference direction cos(theta)=1/7. Constants are nearest codes
    // for (6/7)^5 in Q30 and 7^7/6^6 in Q26 respectively.
    uint3 ref=schlickCode(f0,496782080u);
    return mul30(mul30(ref,metal),mul30(UNIT30-tint,1184564369u));
}
uint3 fresnelCode(uint3 f0,uint metal,uint3 tint,uint vh){
    uint u=UNIT30-vh,u5=pow5Code(u);
    uint3 base=schlickCode(f0,u5);
    uint shape=mul30(mul30(vh,u),u5).x;
    uint3 correction=productShift(correctionCode(f0,metal,tint),shape,26u);
    return base-min(base,correction);
}
uint2 widthCode(uint roughness,uint anisotropy){
    // Floor alpha at 1/2500 to regularize a zero-width lobe.
    uint a=max(429497u,mul30(roughness,roughness).x);
    uint k=mul30(anisotropy,anisotropy).x;
    return uint2(a+mul30(UNIT30-a,k).x,a);
}

// The anisotropic lobe spans seven orders of magnitude. Keep squared
// angular components in Q4.60 and the final density and Smith factor
// in Q32.32, even for a grazing ray and the narrowest permitted lobe.
uint2 mulWide(uint2 a,uint2 b){
    uint2 p=opticalProduct(a.x,b.x);
    uint2 q=addWide(opticalProduct(a.x,b.y),opticalProduct(a.y,b.x));
    return addWide(q,uint2(p.y,a.y*b.y)+uint2(p.x>>31,0u));
}
uint2 divWide(uint2 a,uint2 b){
    // Inputs are at most 3 in Q4.60. Move the divisor to its highest
    // occupied quotient bit, then restore one bit per step.
    uint2 result=0;
    uint steps=33u;
    [loop]while(atLeast(a,b)){
        b=shiftWide(b);
        steps++;
    }
    [loop]for(uint i=0u;i<steps;i++){
        bool take=atLeast(a,b);
        result=shiftWide(result);
        if(take){a=subWide(a,b);result.x|=1u;}
        a=shiftWide(a);
    }
    return addWide(result,uint2(uint(atLeast(a,b)),0u));
}
uint2 normSquare(uint3 v){
    return addWide(addWide(opticalProduct(v.x,v.x),opticalProduct(v.y,v.y)),opticalProduct(v.z,v.z));
}
uint effectiveCode(uint2 a){
    return opticalRoot(opticalProduct(opticalRoot(opticalProduct(a.x,a.y)),UNIT30));
}
uint2 distributionCode(uint3 h,uint2 a){
    // Algebraically equivalent to 1/(pi*ax*ay*|h/alpha|^4).
    // Multiply h/alpha by ay first so no component exceeds one.
    // Directions are homogeneous. Rescale before squaring so an axis
    // one input code long and a full-scale axis have identical density.
    [loop]while(any(h)&&max(max(h.x,h.y),h.z)<UNIT30/2u)h<<=1;
    uint2 ratio=divWide(uint2(a.y,0u),uint2(a.x,0u));
    uint3 scaled=uint3(mulWide(uint2(h.x,0u),ratio).x,h.y,mul30(h.z,a.y).x);
    uint2 norm=normSquare(scaled);
    // Antiparallel light and view have no defined specular half vector.
    uint2 density=0u;
    if(any(norm)){
        uint2 scale=divWide(normSquare(h),opticalProduct(UNIT30,UNIT30));
        uint2 weight=mulWide(scale,divWide(opticalProduct(a.y,UNIT30),norm));
        density=mulWide(mulWide(weight,weight),mulWide(ratio,uint2(1367130551u,0u)));
    }
    return density;
}
uint2 visibilityCode(uint3 v,uint3 l,uint2 a){
    uint3 stretch=uint3(a,UNIT30);
    uint vv=opticalRoot(normSquare(mul30(v,stretch)));
    uint ll=opticalRoot(normSquare(mul30(l,stretch)));
    uint2 denom=addWide(opticalProduct(l.z,vv),opticalProduct(v.z,ll));
    // Original denominator floor of one ten-millionth in Q4.60.
    uint2 floorCode=uint2(3623000765u,26u);
    return divWide(uint2(0u,1u<<27),atLeast(denom,floorCode)?denom:floorCode);
}
uint3 diffuseCode(uint3 base,uint3 fresnel,uint metal){
    return mul30(mul30(base,UNIT30-fresnel),mul30(UNIT30-metal,341782638u));
}
