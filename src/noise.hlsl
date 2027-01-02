uint hash(uint x) {
    x^=x>>16;
    x*=0x7feb352d;
    x^=x>>15;
    x*=0x846ca68b;
    return x^(x>>16);
}
// A cell and a separate fractional coordinate avoid loss of phase in
// long repeats. Hash mantissas keep the original 24 bits of entropy.
int randomCode(uint k){return int(hash(k)>>8)<<3;}
int blendCode(int a,int b,int x){return a+fxMul(x,b-a);}
int cubicCode(int u){return fxMul(fxMul(u,u),3*FX-2*u);}
int noiseCode(int3 cell,int3 phase,uint key){
    int3 f=int3(cubicCode(phase.x),cubicCode(phase.y),cubicCode(phase.z));
    const uint X=0x8da6b343u, Y=0xd8163841u, Z=0xcb1ab31fu;
    uint a=asuint(cell.x)*X+asuint(cell.y)*Y+asuint(cell.z)*Z+key;
    return blendCode(blendCode(blendCode(randomCode(a),randomCode(a+X),f.x),
                     blendCode(randomCode(a+Y),randomCode(a+Y+X),f.x),f.y),
                blendCode(blendCode(randomCode(a+Z),randomCode(a+Z+X),f.x),
                     blendCode(randomCode(a+Z+Y),randomCode(a+Z+Y+X),f.x),f.y),f.z);
}
