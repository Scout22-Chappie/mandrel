// Q31.32 graph arithmetic. Signed two's complement, low word first.
// The error flag travels to the texel status. An invalid operation must
// not be hidden by clamping, a later layer or a zero blend factor.
static bool graphInvalid=false;
static const uint2 GONE=uint2(0u,1u),GHALF=uint2(2147483648u,0u),GZERO=uint2(0u,0u);
struct G3 {uint2 x,y,z;};
// One stateless SM5 instance per dispatch. Every call carries its
// own arithmetic status so no class method depends on mutable globals.
#ifdef LINKED_FIXED
interface IFixedMath {
    uint2 addPair(uint2 a,uint2 b,inout bool fault);
    uint2 multiplyPair(uint2 a,uint2 b,inout bool fault);
    uint2 dividePair(uint2 a,uint2 b,inout bool fault);
    uint2 readMetric(Wide x,inout bool fault);
    G3 multiplyTriple(G3 a,G3 b,inout bool fault);
    uint2 lengthTriple(G3 v,inout bool fault);
    int mulFX(int a,int b);
    int sinFX(int x);
    int smoothFX(int a,int b,int x);
    int noiseFX(int3 c,int3 f,uint key);
    int angleFX(int2 p);
    uint squareRoot(uint2 n);
    uint2 multiplyWords(uint a,uint b);
};
IFixedMath arithmetic;
#endif
struct G4 {G3 xyz;uint2 w;};
G3 g3(uint2 x,uint2 y,uint2 z){G3 v;v.x=x;v.y=y;v.z=z;return v;}
G3 g2(uint2 x,uint2 y){return g3(x,y,GZERO);}
G3 gxy(G3 v){return g2(v.x,v.y);}
G3 splatG(uint2 a){return g3(a,a,a);}
G4 g4(G3 rgb,uint2 a){G4 c;c.xyz=rgb;c.w=a;return c;}
uint2 gi(int x){return uint2(0,uint(x));}
uint2 invalidG(){graphInvalid=true;return GZERO;}
bool negG(uint2 a){return int(a.y)<0;}
bool lessG(uint2 a,uint2 b){return a.y==b.y?a.x<b.x:int(a.y)<int(b.y);}
uint2 gmin(uint2 a,uint2 b){return lessG(a,b)?a:b;}
uint2 gmax(uint2 a,uint2 b){return lessG(a,b)?b:a;}
uint2 gunit(uint2 a){return gmin(GONE,gmax(GZERO,a));}
uint2 gneg(uint2 a){return subWide(0u,a);}
uint2 gabs(uint2 a){return negG(a)?gneg(a):a;}
uint2 addPairCore(uint2 a,uint2 b,inout bool fault){
    uint2 c=addWide(a,b);
    fault=fault||int((a.y^c.y)&(b.y^c.y))<0||all(c==uint2(0,2147483648u));
    return c;
}
uint2 gadd(uint2 a,uint2 b){
#ifdef LINKED_FIXED
    return arithmetic.addPair(a,b,graphInvalid);
#else
    return addPairCore(a,b,graphInvalid);
#endif
}
uint2 gsub(uint2 a,uint2 b){return gadd(a,gneg(b));}
// Split all four limb products in parallel. Keeping the four high
// halves in a single register avoids expanding four scalar multiply
// chains at every call site in an inlined shader.
uint4 highLimbs(uint4 a,uint4 b){
    uint4 x=a&65535u,y=b&65535u;
    uint4 v=(a>>16)*y+((x*y)>>16);
    uint4 w=x*(b>>16)+(v&65535u);
    return (a>>16)*(b>>16)+(v>>16)+(w>>16);
}
uint2 multiplyPairCore(uint2 a,uint2 b,inout bool fault){
    bool neg=negG(a)!=negG(b);
    a=gabs(a);b=gabs(b);
    uint4 lo=a.xxyy*b.xyxy,hi=highLimbs(a.xxyy,b.xyxy);
    uint2 sum=addWide(uint2(lo.y,hi.y),uint2(lo.z,hi.z));
    sum=addWide(sum,uint2(hi.x,lo.w));
    sum=addWide(sum,uint2(lo.x>>31,0));
    fault=fault||hi.w!=0||int(lo.w)<0||negG(sum);
    return neg?gneg(sum):sum;
}
#ifdef SCALAR_CALLS
// DXIL function boundaries carry scalar words. Vector operations remain
// local to the arithmetic implementation and are lowered before validation.
[noinline] void multiplyPairWords(uint al,uint ah,uint bl,uint bh,out uint lo,out uint hi,inout bool fault){
    uint2 result=multiplyPairCore(uint2(al,ah),uint2(bl,bh),fault);
    lo=result.x;hi=result.y;
}
#endif
uint2 gmul(uint2 a,uint2 b){
#ifdef LINKED_FIXED
    return arithmetic.multiplyPair(a,b,graphInvalid);
#elif defined(SCALAR_CALLS)
    uint lo,hi;
    multiplyPairWords(a.x,a.y,b.x,b.y,lo,hi,graphInvalid);
    return uint2(lo,hi);
#else
    return multiplyPairCore(a,b,graphInvalid);
#endif
}
uint leadingPower(uint2 x){
    uint word=x.y!=0u?x.y:x.x;
    return (x.y!=0u?32u:0u)+firstbithigh(word|1u);
}
uint2 dividePairCore(uint2 a,uint2 b,inout bool fault){
    bool neg=negG(a)!=negG(b);
    a=gabs(a);b=gabs(b);
    uint2 r=0;
    bool bad=!any(b)||negG(a)||negG(b);
    if(!bad){
        // Align leading bits. The first quotient bit may be zero.
        // A difference greater than 31 exceeds the Q31.32 range.
        uint k=uint(max(0,int(leadingPower(a))-int(leadingPower(b))));
        bad=k>31u;
        k=min(k,31u);
        b=uint2(b.x<<k,(b.y<<k)|(k==0u?0u:b.x>>(32u-k)));
        [loop]for(uint i=0u;i<33u+k;++i){
            bool take=atLeast(a,b);
            r=shiftWide(r);r.x|=uint(take);
            if(take)a=subWide(a,b);
            a=shiftWide(a);
        }
        r=addWide(r,uint2(uint(atLeast(a,b)),0));
    }
    fault=fault||bad||negG(r);
    return neg?gneg(r):r;
}
#ifdef SCALAR_CALLS
// DXIL function boundaries carry scalar words. Vector operations remain
// local to the arithmetic implementation and are lowered before validation.
[noinline] void dividePairWords(uint al,uint ah,uint bl,uint bh,out uint lo,out uint hi,inout bool fault){
    uint2 result=dividePairCore(uint2(al,ah),uint2(bl,bh),fault);
    lo=result.x;hi=result.y;
}
#endif
uint2 gdiv(uint2 a,uint2 b){
#ifdef LINKED_FIXED
    return arithmetic.dividePair(a,b,graphInvalid);
#elif defined(SCALAR_CALLS)
    uint lo,hi;
    dividePairWords(a.x,a.y,b.x,b.y,lo,hi,graphInvalid);
    return uint2(lo,hi);
#else
    return dividePairCore(a,b,graphInvalid);
#endif
}
uint2 gmix(uint2 a,uint2 b,uint2 f){return gadd(a,gmul(gsub(b,a),f));}
uint2 gsmooth(uint2 a,uint2 b,uint2 x){
    uint2 t=gdiv(gsub(gmin(gmax(x,a),b),a),gsub(b,a));
    return gmul(gmul(t,t),gsub(gi(3),shiftWide(t)));
}
uint2 readMetricCore(Wide x,inout bool fault){
    uint2 v=addWide(uint2(x.fracWords.w,x.whole.x),uint2(x.fracWords.z>>31,0));
    fault=fault||any(x.whole.yz)||((x.whole.w&0x7fffffffu)!=0)||negG(v);
    return (x.whole.w>>31)!=0?gneg(v):v;
}
uint2 gread(Wide x){
#ifdef LINKED_FIXED
    return arithmetic.readMetric(x,graphInvalid);
#else
    return readMetricCore(x,graphInvalid);
#endif
}
G3 gread3(Wide4 v){return g3(gread(v.x),gread(v.y),gread(v.z));}
uint2 gfromFX(int x){return uint2(uint(x)<<5,uint(x>>27));}
int toFX(uint2 a){return int((a.y<<27)+(a.x>>5)+((a.x>>4)&1u));}
int phaseG(uint2 a){return int((a.x>>5)+((a.x>>4)&1u));}
int3 gridG(G3 p){return int3(p.x.y,p.y.y,p.z.y);}
int3 phaseG(G3 p){return int3(phaseG(p.x),phaseG(p.y),phaseG(p.z));}
uint2 brandG(uint key){return gfromFX(randomCode(key));}
uint2 gnoise(G3 p,uint key){return gfromFX(noiseCode(gridG(p),phaseG(p),key));}
G3 gabs(G3 a){return g3(gabs(a.x),gabs(a.y),gabs(a.z));}
G3 gneg(G3 a){return g3(gneg(a.x),gneg(a.y),gneg(a.z));}
#define G_BINARY(name) \
G3 name(G3 a,G3 b){return g3(name(a.x,b.x),name(a.y,b.y),name(a.z,b.z));} \
G3 name(G3 a,uint2 b){return name(a,splatG(b));} \
G3 name(uint2 a,G3 b){return name(splatG(a),b);}
G_BINARY(gadd)
G_BINARY(gsub)
// Vector lanes share all carry and sign operations. Check overflow
// before restoring the sign, including the reserved negative endpoint.
G3 multiplyTripleCore(G3 a,G3 b,inout bool fault){
    uint3 al=uint3(a.x.x,a.y.x,a.z.x),ah=uint3(a.x.y,a.y.y,a.z.y);
    uint3 bl=uint3(b.x.x,b.y.x,b.z.x),bh=uint3(b.x.y,b.y.y,b.z.y);
    bool3 sa=int3(ah)<0,sb=int3(bh)<0;
    ah=sa?0u-ah-uint3(al!=0):ah;al=sa?0u-al:al;
    bh=sb?0u-bh-uint3(bl!=0):bh;bl=sb?0u-bl:bl;
    uint3 top=ah*bh;
    uint3 x=highLimbs(uint4(al,0),uint4(bl,0)).xyz+((al*bl)>>31);
    uint3 y=x+al*bh;
    uint3 z=y+ah*bl;
    uint3 high=top+uint3(y<x)+uint3(z<y)
        +highLimbs(uint4(al,0),uint4(bh,0)).xyz+highLimbs(uint4(ah,0),uint4(bl,0)).xyz;
    fault=fault||any(highLimbs(uint4(ah,0),uint4(bh,0)))||any(int3(top|high)<0);
    bool3 neg=sa!=sb;
    high=neg?0u-high-uint3(z!=0):high;
    z=neg?0u-z:z;
    return g3(uint2(z.x,high.x),uint2(z.y,high.y),uint2(z.z,high.z));
}
G3 gmul(G3 a,G3 b){
#ifdef LINKED_FIXED
    return arithmetic.multiplyTriple(a,b,graphInvalid);
#elif defined(SCALAR_CALLS)
    G3 result;
    result.x=gmul(a.x,b.x);
    result.y=gmul(a.y,b.y);
    result.z=gmul(a.z,b.z);
    return result;
#else
    return multiplyTripleCore(a,b,graphInvalid);
#endif
}
G3 gmul(G3 a,uint2 b){return gmul(a,splatG(b));}
G3 gmul(uint2 a,G3 b){return gmul(splatG(a),b);}
G_BINARY(gdiv)
G_BINARY(gmin)
G_BINARY(gmax)
G3 gmix(G3 a,G3 b,uint2 t){return gadd(a,gmul(gsub(b,a),t));}
G4 gadd4(G4 a,G4 b){return g4(gadd(a.xyz,b.xyz),gadd(a.w,b.w));}
G4 gscale4(G4 a,uint2 t){return g4(gmul(a.xyz,t),gmul(a.w,t));}
uint2 gdot(G3 a,G3 b){
    G3 p=gmul(a,b);
    return gadd(gadd(p.x,p.y),p.z);
}
G3 gcross(G3 a,G3 b){
    return gsub(gmul(g3(a.y,a.z,a.x),g3(b.z,b.x,b.y)),gmul(g3(a.z,a.x,a.y),g3(b.y,b.z,b.x)));
}
// A component can occupy all 63 magnitude bits. The sum of three
// squares fits 128 bits. Do not truncate a small perpendicular component
// near the largest representable radius, where it can cause overflow.
uint4 graphSquare(uint2 a){
    a=gabs(a);
    uint2 lo=opticalProduct(a.x,a.x),hi=opticalProduct(a.y,a.y);
    uint2 crossTerm=shiftWide(opticalProduct(a.x,a.y));
    uint mid=lo.y+crossTerm.x;
    return uint4(lo.x,mid,addWide(hi,uint2(crossTerm.y+uint(mid<lo.y),0)));
}
uint4 graphSum(uint4 a,uint4 b){
    uint2 lo=addWide(a.xy,b.xy);
    return uint4(lo,addWide(addWide(a.zw,b.zw),uint2(uint(!atLeast(lo,a.xy)),0)));
}
uint2 lengthTripleCore(G3 v,inout bool fault){
    uint4 n=graphSum(graphSquare(v.x),graphSum(graphSquare(v.y),graphSquare(v.z)));
    fault=fault||n.w>=1073741824u;
    uint2 r=0,rem=0;
    [loop]for(int k=0;k<63;k++){
        bool carry=(rem.y>>30)!=0;
        rem=shiftWide(shiftWide(rem));rem.x|=(n.w>>28)&3u;
        n=(n<<2)|uint4(0,n.xyz>>30);
        uint2 trial=shiftWide(shiftWide(r));trial.x|=1u;
        bool take=carry||atLeast(rem,trial);
        if(take)rem=subWide(rem,trial);
        r=shiftWide(r);r.x|=uint(take);
    }
    r=addWide(r,uint2(uint(!atLeast(r,rem)),0));
    fault=fault||negG(r);
    return r;
}
#ifdef SCALAR_CALLS
[noinline] void lengthWords(uint a,uint b,uint c,uint d,uint e,uint f,out uint lo,out uint hi,inout bool fault){
    uint2 r=lengthTripleCore(g3(uint2(a,b),uint2(c,d),uint2(e,f)),fault);
    lo=r.x;hi=r.y;
}
#endif
uint2 glength(G3 v){
#ifdef LINKED_FIXED
    return arithmetic.lengthTriple(v,graphInvalid);
#elif defined(SCALAR_CALLS)
    uint lo,hi;
    lengthWords(v.x.x,v.x.y,v.y.x,v.y.y,v.z.x,v.z.y,lo,hi,graphInvalid);
    return uint2(lo,hi);
#else
    return lengthTripleCore(v,graphInvalid);
#endif
}
uint2 gluma(G3 c){return gdot(c,g3(uint2(913110047u,0),uint2(3071760610u,0),uint2(310096639u,0)));}
uint2 gwave(uint2 p,uint2 period){
    int v=fxCos(phaseG(gdiv(p,period)));
    return uint2(uint(FX+v)<<4,uint(v==FX));
}

#ifdef LINKED_FIXED
class FixedMath : IFixedMath {
    uint2 addPair(uint2 a,uint2 b,inout bool fault){return addPairCore(a,b,fault);}
    uint2 multiplyPair(uint2 a,uint2 b,inout bool fault){return multiplyPairCore(a,b,fault);}
    uint2 dividePair(uint2 a,uint2 b,inout bool fault){return dividePairCore(a,b,fault);}
    uint2 readMetric(Wide x,inout bool fault){return readMetricCore(x,fault);}
    G3 multiplyTriple(G3 a,G3 b,inout bool fault){return multiplyTripleCore(a,b,fault);}
    uint2 lengthTriple(G3 v,inout bool fault){return lengthTripleCore(v,fault);}
    int mulFX(int a,int b){return fxMul(a,b);}
    int sinFX(int x){return fxSin(x);}
    int smoothFX(int a,int b,int x){return fxSmooth(a,b,x);}
    int noiseFX(int3 c,int3 f,uint key){return noiseCode(c,f,key);}
    int angleFX(int2 p){return azimuthTurns(p);}
    uint squareRoot(uint2 n){return opticalRoot(n);}
    uint2 multiplyWords(uint a,uint b){return opticalProduct(a,b);}
};
// Scalar lowering uses fewer simultaneously live limb vectors. The two
// implementations have identical signed rounding and sticky fault flags.
class ScalarMath : FixedMath {
    G3 multiplyTriple(G3 a,G3 b,inout bool fault){
        G3 v;
        v.x=multiplyPairCore(a.x,b.x,fault);
        v.y=multiplyPairCore(a.y,b.y,fault);
        v.z=multiplyPairCore(a.z,b.z,fault);
        return v;
    }
};
#define fxMul arithmetic.mulFX
#define fxSin arithmetic.sinFX
#define fxSmooth arithmetic.smoothFX
#define noiseCode arithmetic.noiseFX
#define azimuthTurns arithmetic.angleFX
#define opticalRoot arithmetic.squareRoot
#define opticalProduct arithmetic.multiplyWords
#define fxCos(t) arithmetic.sinFX((t)+FX/4)
#define weighted(m,x) arithmetic.mulFX(fxK(m),(x))
#endif
