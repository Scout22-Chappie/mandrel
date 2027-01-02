// Unsigned double-word arithmetic shared by visibility, optics and the UV bake.
uint2 opticalProduct(uint a,uint b){
    uint a0=a&65535u,b0=b&65535u;
    uint p=a0*b0;
    uint q=(a>>16)*b0+(p>>16);
    uint r=a0*(b>>16)+(q&65535u);
    return uint2(a*b,(a>>16)*(b>>16)+(q>>16)+(r>>16));
}
uint2 addWide(uint2 a,uint2 b){
    uint s=a.x+b.x;
    return uint2(s,a.y+b.y+uint(s<a.x));
}
uint2 shiftWide(uint2 a){return uint2(a.x<<1,(a.y<<1)|(a.x>>31));}
bool atLeast(uint2 a,uint2 b){return a.y==b.y?a.x>=b.x:a.y>b.y;}
uint2 subWide(uint2 a,uint2 b){
    return uint2(a.x-b.x,a.y-b.y-uint(a.x<b.x));
}
uint2 signedProduct(int a,int b){
    uint2 p=opticalProduct(uint(abs(a)),uint(abs(b)));
    return (a^b)<0?subWide(0,p):p;
}
uint2 edgeAt(int2 a,int2 b,int2 p){
    int2 d=b-a,r=p-a;
    return subWide(signedProduct(d.x,r.y),signedProduct(d.y,r.x));
}
bool covered(uint2 e,int2 d){
    return int(e.y)>=0 && (any(e!=0) || d.y<0 || (d.y==0 && d.x>0));
}
// Q1.31. Round cumulative weights so the three weights are nonnegative
// and sum to exactly one, including samples on a shared edge.
uint fraction31(uint2 num,uint2 den){
    uint bits=0;
    [loop]for(uint i=0;i<31;++i){
        num=shiftWide(num);
        bool take=atLeast(num,den);
        if(take)num=subWide(num,den);
        bits=bits*2u+uint(take);
    }
    return bits+uint(atLeast(shiftWide(num),den));
}
uint3 baryCodes(uint2 a,uint2 b,uint2 c){
    uint2 ab=addWide(a,b),total=addWide(ab,c);
    uint x=fraction31(a,total),xy=fraction31(ab,total);
    return uint3(x,xy-x,0x80000000u-xy);
}
uint2 scale31(uint2 a,uint f){
    uint2 p=opticalProduct(a.x,f);
    uint2 r=addWide(opticalProduct(a.y,f),uint2(p.y,0));
    return addWide(shiftWide(r),uint2((p.x>>31)+((p.x>>30)&1u),0));
}
uint opticalRoot(uint2 n){
    // Restoring root, bounded by sqrt(3) in Q2.30.
    uint r=0;
    uint2 rem=0;
    [loop]for(uint i=0u;i<31u;i++){
        rem=shiftWide(shiftWide(rem));rem.x|=(n.y>>28)&3u;
        n=shiftWide(shiftWide(n));
        uint2 trial=uint2((r<<2)|1u,r>>30);
        bool take=atLeast(rem,trial);
        if(take)rem=subWide(rem,trial);
        r=(r<<1)|uint(take);
    }
    return r+uint(rem.y!=0u||rem.x>r);
}
