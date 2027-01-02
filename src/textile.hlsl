// Signed Q4.27. Keep whole yarn periods separate so fine phase does not
// lose bits at the far end of a long pattern piece.
static const int FX=134217728;
struct YarnPoint { int2 cell; int2 phase; int cut; int lockPhase; };
int fxMul(int x,int y) {
    uint a=uint(abs(x)),b=uint(abs(y));
    uint a0=a&65535u,b0=b&65535u;
    uint u=a0*b0;
    uint v=(a>>16)*b0+(u>>16);
    uint w=a0*(b>>16)+(v&65535u);
    uint hi=(a>>16)*(b>>16)+(v>>16)+(w>>16);
    int result=int((hi<<5)+((w&65535u)>>11)+((w>>10)&1u));
    return (x^y)<0?-result:result;
}
// Coefficients are decimal thousandths.
int fxK(int m){
    uint n=uint(abs(m));
    int result=int(n*134217u+(n*728u+500u)/1000u);
    return m<0?-result:result;
}
int weighted(int m,int x){return fxMul(fxK(m),x);}
int fxSmooth(int a,int b,int x){
    int lo=fxK(a),hi=fxK(b);
    uint d=uint(b-a);
    int inv=int((134217728u/d)*1000u+((134217728u%d)*1000u+d/2u)/d);
    int u=clamp(fxMul(clamp(x,lo,hi)-lo,inv),0,FX);
    return fxMul(fxMul(u,u),3*FX-2*u);
}
int fxSin(int t){
    // sin(pi*x/2) on [-1,1], degree 13. Coefficients are the rounded
    // integers 2^27*(pi/2)^k/k! for odd k.
    int x=4*(t&(FX-1));
    if(x>2*FX)x-=4*FX;
    if(x>FX)x=2*FX-x;
    if(x<-FX)x=-2*FX-x;
    int z=fxMul(x,x);
    int r=fxMul(z,8)-483;
    r=fxMul(z,r)+21534;
    r=fxMul(z,r)-628374;
    r=fxMul(z,r)+10696163;
    r=fxMul(z,r)-86699834;
    return fxMul(x,fxMul(z,r)+210828714);
}
int fxCos(int t){return fxSin(t+FX/4);}
int cycles(int radians){return fxMul(radians,21361415);}
// Return two periods modulo 2, preserving row parity for staggered pores.
// Frequency is an exact rational in hundredths of a cycle.
int scaledCycles(int whole,int phase,uint frequency){
    int residue=int((uint(abs(whole))%200u)*frequency%200u);
    if(whole<0)residue=-residue;
    uint offset=uint(200+residue)%200u;
    uint lo=uint(phase);
    uint numerator=(lo%100u)*frequency+28u*offset;
    uint code=offset*1342177u+(lo/100u)*frequency+(numerator+50u)/100u;
    return int(code&uint(2*FX-1));
}
// Full products keep the low bits near the origin. Rounding the squared
// radius first would turn the zero vector into a nonzero length.
uint2 squareCode(int x){
    uint a=uint(abs(x)),lo=a&65535u,hi=a>>16;
    uint middle=2u*lo*hi+((lo*lo)>>16);
    return uint2(a*a,hi*hi+(middle>>16));
}
uint2 sumCode(uint2 a,uint2 b){
    uint lo=a.x+b.x;
    return uint2(lo,a.y+b.y+uint(lo<a.x));
}
int rootCode(uint2 n){
    uint r=0u,rem=0u;
    // The input vector length is strictly less than 2^30.
    [loop]for(int k=0;k<30;k++){
        rem=(rem<<2)|(n.y>>26&3u);
        n.y=(n.y<<2)|(n.x>>30); n.x<<=2;
        uint test=(r<<2)|1u;
        uint take=uint(rem>=test);
        rem-=test*take;
        r=(r<<1)|take;
    }
    return int(r+uint(rem>r));
}
int fxLength(int x,int y){
    return min(FX,rootCode(sumCode(squareCode(x),squareCode(y))));
}

int unitRatio(int x,int y){
    uint n=uint(abs(x)),d=uint(y);
    int rounded=FX;
    if(n<d){
    uint v=0u;
    [loop]for(int k=0;k<27;++k){
        n<<=1;
        uint take=uint(n>=d);
        n-=d*take;
        v=(v<<1)|take;
    }
    rounded=int(v+uint(2u*n>=d));
    }
    return x<0?-rounded:rounded;
}

// CORDIC atan(2^-i) in turns, 28 fractional bits. Scale both
// components equally before vectoring near the axis.
static const int arcs[27]={33554432,19808338,10466182,5312797,2666708,1334654,667490,333765,166885,83443,41722,20861,10430,5215,2608,1304,652,326,163,81,41,20,10,5,3,1,1};
int azimuthTurns(int2 v){
    int result=0;
    if(v.y==0)result=v.x<0?FX/2:0;
    else if(v.x==0)result=v.y<0?-FX/4:FX/4;
    else {
    [unroll]for(int k=0;k<4;k++)if(max(abs(v.x),abs(v.y))>FX)v>>=1;
    [loop]for(int j=0;j<26 && max(abs(v.x),abs(v.y))<FX/2;j++)v*=2;
    int z=0;
    if(v.x<0){z=v.y>0?FX:-FX;v=-v;}
    [unroll]for(int i=0;i<27;i++){
        if(v.y==0)break;
        int signY=v.y<0?-1:1;
        v+=signY*int2(v.y>>i,-(v.x>>i));
        z+=signY*arcs[i];
    }
    result=(z+1)>>1;
    }
    return result;
}

int twillCode(int2 cell,int2 phase){
    bool warp=((cell.x-cell.y)&3)<2;
    int d=(warp?phase.x:phase.y)-FX/2;
    int body=FX-4*fxMul(d,d);
    int weave=fxMul(body,fxK(740)+weighted(85,fxCos(4*d)));
    return weave+(warp?fxK(130):-fxK(130))-fxK(440);
}
