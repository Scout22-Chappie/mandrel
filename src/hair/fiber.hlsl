// A ribbon is filtered in normalized transverse coordinates. Dividing
// distances by the fiber count keeps even the widest cards in Q4.27.
// Integration uses the full footprint, including tapered flyaway ends.
struct FiberData {int4 base,normal,orm,geometry;};
int fiberRoot(int n){
    uint v=uint(max(n,0));
    return rootCode(uint2(v<<27,v>>5));
}
int fiberRandom(uint k){return int(hash(k)>>8)<<3;}
int narrowRamp(int x){
    int t=unitRatio(max(x,0),fxK(37));
    return fxMul(fxMul(t,t),3*FX-2*t);
}
int perFiber(int value,uint count){
    int n=int((uint(abs(value))+count/2u)/count);
    return value<0?-n:n;
}
int centerCode(uint j,uint count){
    uint n=2u*j+1u, d=2u*count;
    return int((134217728u/d)*n+((134217728u%d)*n+count)/d);
}
FiberData strand(int2 uv,uint count,int footprint,int diameter,uint salt,int3 dye,int roughness,int variationGain,int grade) {
    int t=clamp(uv.x,0,FX);
    int sway=fxMul(weighted(520,fxSin(cycles(weighted(5700,t))+fiberRandom(salt))),t);
    // 1/0.92 as a Q27 rational. The pixel interval and the strand centre
    // use the same unit, including the guard space on both ribbon edges.
    int row=fxMul(uv.y-FX/2,145888835)+FX/2-perFiber(sway,count);
    int radius=fxMul(footprint,72944417);
    int remain=FX,weight=0,slope=0,value=0,variation=0,tilt=0,relief=0;
    // Four pitch units enclose all possible motion and width terms.
    int guard=perFiber(4*FX,count);
    [loop]for(uint j=0u;j<count;j++){
        int center=centerCode(j,count);
        if(abs(row-center)>radius+guard)continue;
        uint key=hash(salt+j*0x9e3779b9u);
        int a=fiberRandom(key),b=fiberRandom(key+1u),c=fiberRandom(key+2u),d=fiberRandom(key+3u);
        int tip=fxK(560)+weighted(430,fiberRoot(c));
        int end=unitRatio(max(0,tip-t),fxK(350));
        int w=fxMul(fxSmooth(0,140,t),FX-end);
        int outer=abs(2*center-FX);
        int motion=fxSin(a+fxMul(t,fxK(570)+weighted(470,b)));
        int fly=weighted(d>fxK(810)?4400:1700,b-FX/2);
        int drift=weighted(690,a-FX/2)+fxMul(motion,fxK(240)+weighted(370,t))+fxMul(t,fly);
        int dist=row-center-perFiber(drift,count);
        int width=fxMul(diameter,fxK(330)+weighted(210,d));
        width=perFiber(fxMul(fxMul(width,fiberRoot(end)),fxK(550)+weighted(450,fxSmooth(0,130,t))),count);
        int overlap=max(0,min(dist+radius,width)-max(dist-radius,-width));
        if(overlap==0)continue;
        int area=unitRatio(overlap,2*radius);
        int env=fxMul(FX-weighted(920,fxSmooth(660,1030,outer)),fxSmooth(0,88,t-weighted(55,a)));
        int opacity=fxMul(fxMul(area,env),fxK(970)-weighted(130,w));
        remain=fxMul(remain,FX-opacity);
        int mass=fxMul(opacity,FX-weighted(400,weight));
        int x=unitRatio(dist,max(perFiber(fxK(1),count),width));
        slope+=fxMul(mass,x);
        relief+=fxMul(mass,fiberRoot(FX-fxMul(x,x)));
        value+=fxMul(mass,b-FX/2);
        variation+=fxMul(mass,d-FX/2);
        tilt+=fxMul(mass,weighted(280,a-FX/2)+weighted(40,motion));
        weight+=mass;
    }
    int denom=max(fxK(1),weight);
    int lum=unitRatio(value,denom),gloss=unitRatio(variation,denom);
    int alpha=fxMul(fxMul(FX-remain,narrowRamp(uv.y)),narrowRamp(FX-uv.y));
    int3 gains=FX+int3(weighted(1440,lum),weighted(1170,lum),weighted(830,lum))+weighted(230,gloss);
    int3 color;
    [unroll]for(uint i=0;i<3;i++)color[i]=fxMul(fxMul(dye[i],fxK(700)+weighted(420,t)),gains[i]);
    int rough=roughness+fxMul(variationGain,gloss-weighted(240,lum));
    int x=unitRatio(tilt,denom),y=fxMul(grade,unitRatio(slope,denom));
    int len=fiberRoot(FX+fxMul(x,x)+fxMul(y,y));
    FiberData result;
    result.base=int4(color,alpha);
    result.normal=int4(unitRatio(x,len),unitRatio(y,len),unitRatio(FX,len),FX);
    result.orm=int4(fxK(370)+weighted(600,fxSmooth(0,840,t))+weighted(30,lum),clamp(rough,0,FX),0,0);
    result.geometry=int4(FX/2+weighted(450,y),unitRatio(relief,denom),t,FX);
    return result;
}
