// Position is split into cell and Q4.27 phase. Compare exact squared
// distances (54 fractional bits) before rounding either radius.
uint graphKey(int3 cell,uint seedKey){
    uint3 a=asuint(cell);
    return hash(a.x*0x8da6b343u+a.y*0xd8163841u+a.z*0xcb1ab31fu+seedKey);
}
uint2 squared3(int3 p){return sumCode(sumCode(squareCode(p.x),squareCode(p.y)),squareCode(p.z));}
bool ltSquared(uint2 a,uint2 b){return a.y==b.y?a.x<b.x:a.y<b.y;}
int3 cellRadii(int3 home,int3 phase,bool volume,int jitter,uint key){
    if(!volume)home.z=0;
    int3 q=phase-FX/2;
    // The home cell and the neighbour across its closest face put F2
    // below sqrt(3). No cell outside this stencil can be nearer.
    uint2 f1=squareCode(2*FX),f2=f1;
    int id=0;
    [loop]for(uint i=0;i<(volume?125u:25u);++i){
        int3 delta=int3(i%5u,(i/5u)%5u,volume?i/25u:2u)-2;
        int3 d=delta*FX-q;
        if(!volume)d.z=0;
        int3 lo=max(abs(d)-((jitter+1)>>1),0);
        if(ltSquared(f2,squared3(lo)))continue;
        uint k=graphKey(home+delta,key);
        d.x+=fxMul(jitter,randomCode(k)-FX/2);
        d.y+=fxMul(jitter,randomCode(k+1)-FX/2);
        if(volume)d.z+=fxMul(jitter,randomCode(k+2)-FX/2);
        uint2 r=squared3(d);
        if(ltSquared(r,f1)){f2=f1;f1=r;id=randomCode(k+3);}
        else if(ltSquared(r,f2))f2=r;
    }
    int first=rootCode(f1);
    return int3(first,rootCode(f2)-first,id);
}
struct FractalSum{int sum,total,weight,feedback;};
FractalSum octave(FractalSum s,int a,int gain,bool ridge){
    if(ridge){
        a=FX-abs(2*a-FX);
        a=fxMul(fxMul(a,a),s.feedback);
        s.feedback=min(FX,2*a);
    }
    s.sum+=fxMul(s.weight,a);
    s.total+=s.weight;
    s.weight=fxMul(s.weight,gain);
    return s;
}
