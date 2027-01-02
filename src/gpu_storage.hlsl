// Wide input is signed magnitude Q127.128. Geometry and HDR retain
// Q31.32, bounded normals and material fractions use signed Q4.27.
G3 positionCode(Wide3 p){return g3(gread(p.x),gread(p.y),gread(p.z));}
G3 pairCode(Wide2 p){return g2(gread(p.x),gread(p.y));}
int scalarFX(Wide a){
    uint2 v=gread(a);
    graphInvalid=graphInvalid||gabs(v).y>=16u;
    return toFX(v);
}
int3 readFX(Wide3 v){return int3(scalarFX(v.x),scalarFX(v.y),scalarFX(v.z));}
int3 rgbFX(Wide4 v){return int3(scalarFX(v.x),scalarFX(v.y),scalarFX(v.z));}
int3 triplet(int x,int y,int z){return int3(fxK(x),fxK(y),fxK(z));}
int3 productFX(int3 a,int3 b){
    int3 v=int3(productShift(uint3(abs(a)),uint3(abs(b)),27u));
    return (a^b)<0?-v:v;
}
int3 mixFX(int3 a,int3 b,int t){return a+productFX(b-a,t);}
int innerFX(int3 a,int3 b){
    int3 p=productFX(a,b);
    return p.x+p.y+p.z;
}
int3 crossFX(int3 a,int3 b){return productFX(a.yzx,b.zxy)-productFX(a.zxy,b.yzx);}
int rootFX(int v){return int(opticalRoot(uint2(uint(v)<<27,uint(v)>>5)));}
int lengthFX(int3 a){return int(opticalRoot(normSquare(uint3(abs(a)))));}
int3 normalFX(int3 v){
    // The zero half-vector of antiparallel directions has no lobe.
    int3 n=0;
    if(any(v)){
        // Align the largest component to bit 28. Its square and
        // the sum of all three squares are bounded by 3 * 2^58.
        uint3 magnitude=uint3(abs(v));
        uint bit=leadingPower(uint2(max(magnitude.x,max(magnitude.y,magnitude.z)),0));
        uint3 scaled=bit>28u?magnitude>>(bit-28u):magnitude<<(28u-bit);
        v=v<0?-int3(scaled):int3(scaled);
        int d=lengthFX(v);
        n=int3(unitRatio(v.x,d),unitRatio(v.y,d),unitRatio(v.z,d));
    }
    return n;
}
int3 perpendicular(int3 n){
    return normalFX(crossFX(abs(n.y)<fxK(950)?int3(0,FX,0):int3(FX,0,0),n));
}
int3 reflectionFX(int3 eye,int3 n){return productFX(n,2*innerFX(eye,n))-eye;}
int3 refractionFX(int3 eye,int3 n,int eta){
    int mu=innerFX(eye,n);
    int rad=FX-fxMul(fxMul(eta,eta),FX-fxMul(mu,mu));
    int3 dir=0;
    if(rad>=0)dir=productFX(n,fxMul(eta,mu)-rootFX(rad))-productFX(eye,eta);
    return dir;
}
G3 wideFX(int3 v){return g3(gfromFX(v.x),gfromFX(v.y),gfromFX(v.z));}
int3 narrowFX(G3 v){return int3(toFX(v.x),toFX(v.y),toFX(v.z));}
int3 directionFX(G3 v,uint2 minimum){
    uint2 d=gmax(glength(v),minimum);
    int3 result=0;
    if(any(d))result=narrowFX(gdiv(v,d));
    return result;
}
G3 timesFX(G3 a,int3 b){return gmul(a,wideFX(b));}
G3 scaleFX(G3 a,int f){return gmul(a,gfromFX(f));}
uint2 q30ToWide(uint x){return uint2(x<<2,x>>30);}
uint2 q31ToWide(uint x){return uint2(x<<1,x>>31);}
int from30(uint x){return int((x+4u)>>3);}
uint fxTo30(int x){return uint(clamp(x,0,FX))<<3;}
int3 unitRGB(G3 v){return narrowFX(gmin(GONE,gmax(GZERO,v)));}
int metricRamp(int a,int b,uint2 x){
    return toFX(gsmooth(gi(a),gi(b),x));
}
uint2 metric(int thousandths){
    uint n=uint(abs(thousandths)),r=n%1000u;
    uint2 v=uint2(4294967u*r+(296u*r+500u)/1000u,n/1000u);
    return thousandths<0?gneg(v):v;
}
int fractionRamp(int a,int b,int x){
    int lo=fxK(a),hi=fxK(b);
    int u=unitRatio(clamp(x-lo,0,hi-lo),hi-lo);
    return fxMul(fxMul(u,u),3*FX-2*u);
}
int cubeFX(int x){return fxMul(x,fxMul(x,x));}
int fifthFX(int x){return from30(pow5Code(fxTo30(x)));}
int powIntegerFX(int x,uint n){
    uint v=fxTo30(x),result=UNIT30;
    [loop]while(n!=0u){
        if(n&1u)result=mul30(result,v).x;
        v=mul30(v,v).x;n>>=1;
    }
    return from30(result);
}
// Binary logarithm by successive squaring on [1,2). The mantissa
// retains 30 fractional bits. Output is a signed Q6.25 exponent.
int logMantissa(uint m,int exponent){
    uint bits=0;
    [loop]for(uint i=0u;i<25u;++i){
        uint square=mul30(m,m).x;
        uint carry=uint(square>=2u*UNIT30);
        bits=2u*bits+carry;
        m=square>>carry;
    }
    return exponent*33554432+int(bits);
}
uint mipLevel(uint2 rho,uint levels){
    uint lod=0;
    if(rho.y>=32768u){lod=(levels-1u)<<16;}
    else if(rho.y!=0u){
        uint e=leadingPower(rho)-32u;
        uint m=(rho.y<<(30u-e))|(rho.x>>(2u+e));
        lod=min((levels-1u)<<16,(uint(logMantissa(m,int(e)))+256u)>>9);
    }
    return lod;
}
// 2^(-x), x in Q6.25. Horner coefficients ln(2)^k/k! on [0,1].
int decayFX(uint x){
    uint whole=x>>25;
    int v=int(x&33554431u)<<2;
    int a=1;
    a=fxMul(-v,a)+14;
    a=fxMul(-v,a)+177;
    a=fxMul(-v,a)+2047;
    a=fxMul(-v,a)+20674;
    a=fxMul(-v,a)+178960;
    a=fxMul(-v,a)+1290923;
    a=fxMul(-v,a)+7449635;
    a=fxMul(-v,a)+32242656;
    a=fxMul(-v,a)+93032640;
    int r=FX-fxMul(v,a);
    return whole>=28u?0:whole==0u?r:(r+int(1u<<(whole-1u)))>>whole;
}
int powerFX(int x,int exponent){
    int result=0;
    if(x>0){
        uint top=leadingPower(uint2(uint(x),0));
        int l=logMantissa(uint(x)<<(30u-top),int(top)-27);
        uint2 product=opticalProduct(uint(-l),uint(exponent));
        uint v=(product.y<<5)|(product.x>>27);
        result=product.y>=0x08000000u?0:decayFX(v);
    }
    return result;
}
