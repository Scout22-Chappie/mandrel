// Plate height and pigment use the same Q4.27 basis as the textiles.
// The cell parity, not the atlas orientation, selects the staggered row.
int ridgeBell(int x){
    // exp(-19*x*x) by range reduction and five squarings.
    int z=weighted(9500,fxMul(x,x))>>4;
    int p=370;
    p=3329-fxMul(z,p);
    p=26631-fxMul(z,p);
    p=186414-fxMul(z,p);
    p=1118481-fxMul(z,p);
    p=5592405-fxMul(z,p);
    p=22369621-fxMul(z,p);
    p=67108864-fxMul(z,p);
    p=FX-fxMul(z,p);
    p=FX-fxMul(z,p);
    [unroll]for(int k=0;k<5;k++)p=fxMul(p,p);
    return p;
}
int shingle(int2 phase,int row){
    int d=-FX;
    [unroll]for(int i=0;i<2;i++){
        int x=2*((phase.x+((row+i)&1)*(FX/2))&(FX-1))-FX;
        int y=phase.y-i*FX;
        int lip=FX-weighted(580,fxMul(x,x));
        int h=fxMul(fxSmooth(-50,90,y+lip),FX-fxSmooth(120,1000,y));
        h=fxMul(h,FX-fxSmooth(760,1000,abs(x)));
        h=fxMul(h,fxK(670)-weighted(320,y)+weighted(170,ridgeBell(x)));
        d=max(d,h);
    }
    return d-fxK(400);
}
int faunaHeight(int3 phase,int3 cell,int3 n,uint kind,int noiseCode,int carrier){
    int a=noiseCode-FX/2;
    int result=0;
    if(kind==28u){
        int scratch=abs(((carrier+weighted(65,a))&(FX-1))-FX/2);
        int x=unitRatio(max(0,scratch-fxK(12)),fxK(33));
        int fade=fxMul(fxMul(x,x),3*FX-2*x);
        result=weighted(210,a)-weighted(440,fxSmooth(180,340,a))-weighted(330,FX-fade);
    }
    else if(kind==30u){
        int spoke=int((58u*uint(azimuthTurns(n.xy)))&uint(FX-1));
        result=weighted(420,a)+weighted(120,fxSin(spoke+carrier+cycles(2*a)));
    }
    else if(kind==31u)result= weighted(330,a)+weighted(190,fxSin(carrier+cycles(a)));
    else{
    int3 plates=int3(shingle(phase.zy,cell.y),shingle(phase.xz,cell.z),shingle(phase.xy,cell.y));
    int total=0,h=0;
    [unroll]for(uint i=0;i<3;i++){
        int w=fxMul(n[i],n[i]);
        w=fxMul(w,w);
        total+=w;h+=fxMul(w,plates[i]);
    }
    result=unitRatio(h,total)+weighted(190,a);
    }
    return result;
}
int pulseMask(int3 noiseCodes,int vertical,int thin,int ridge){
    int c=noiseCodes.x+weighted(380,noiseCodes.y)+weighted(110,noiseCodes.z);
    int r=abs(((weighted(2300,c)+vertical)&(FX-1))-FX/2);
    return fxMul(FX-fxSmooth(25,125,r),clamp(fxK(650)+weighted(420,thin)+weighted(250,ridge),0,FX));
}
int3 amber(int2 h){
    int r=fxLength(h.x,h.y);
    int angle=azimuthTurns(h);
    int a=int((104u*uint(angle))&uint(FX-1)),b=int((55u*uint(angle))&uint(FX-1));
    int spoke=fxK(850)+weighted(130,fxSin(a+cycles(6*r)))+
              weighted(150,fxSin(b+cycles(fxSin(cycles(12*r)))));
    int v=fxSmooth(170,800,r);
    int y=weighted(1500,h.y);
    int open=fxSmooth(870,1000,abs(h.x)*6+fxMul(y,y));
    int rim=FX-weighted(960,fxSmooth(680,910,r));
    int3 iris=int3(FX-weighted(710,v),fxK(470)-weighted(412,v),fxK(34)-weighted(27,v));
    [unroll]for(int i=0;i<3;i++)iris[i]=fxMul(fxK(4)+fxMul(fxMul(iris[i],spoke)-fxK(4),open),rim);
    return iris;
}
void faunaFinish(uint kind,int2 radial,int h,int spots,int broad,inout int3 col,inout int rough,inout int ao){
    int seam=FX-fxSmooth(-410,-70,h);
    int gain=weighted(620,h)+weighted(540,spots-FX/2)+weighted(440,broad-FX/2);
    int3 shade=max(fxK(160),FX+int3(weighted(1450,gain),gain,weighted(810,gain))-weighted(340,seam));
    [unroll]for(int i=0;i<3;i++)col[i]=fxMul(col[i],shade[i]);
    if(kind==30u)col=amber(radial);
    rough+=weighted(110,spots-FX/2)-weighted(68,h);
    ao=fxMul(ao,FX-weighted(340,seam)-weighted(90,FX-spots));
}
