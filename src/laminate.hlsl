// Volume-noise inputs and textile parameters are signed Q4.27.
int poreHeight(int fine,int pores,uint kind){
    int grain=fine-FX/2;
    int pits=fxSmooth(610,860,pores);
    return kind==17u?weighted(240,grain)-weighted(620,pits)
                    :weighted(330,grain)+weighted(210,pores)-fxK(110);
}
int2 cutSeam(YarnPoint p){
    int d=min(abs(p.cut-fxK(1420)),abs(p.cut-fxK(3420)));
    int groove=FX-fxSmooth(160,690,d);
    int stitch=FX-fxSmooth(260,450,abs(p.lockPhase-FX/2));
    return int2(groove,fxMul(FX-fxSmooth(150,360,d),stitch));
}
int wovenHeight(YarnPoint p,uint kind){
    int x=p.phase.x,y=p.phase.y;
    int h=weighted(120,fxCos(scaledCycles(p.cell.x,x,148u)+cycles(fxSin(y))))
         +weighted(90,fxCos(scaledCycles(p.cell.y,y,214u)+cycles(fxSin(x))));
    if(kind==19u){
        int r=scaledCycles(p.cell.y,y,118u);
        int s=scaledCycles(p.cell.x,x,84u)+((r&FX)>>1);
        int g=weighted(930,(s&(FX-1))-FX/2);
        int v=weighted(1080,(r&(FX-1))-FX/2);
        int pore=FX-fxSmooth(190,390,fxLength(g,v));
        int wobble=weighted(1300,fxSin(scaledCycles(p.cell.y,y,236u)));
        h=weighted(90,fxCos(scaledCycles(p.cell.x,x,335u)+cycles(wobble)))
         +weighted(60,fxCos(scaledCycles(p.cell.y,y,472u)))-weighted(830,pore);
    }else if(kind==21u){
        h=weighted(290,fxCos(x+2*y))+weighted(190,fxCos(x-2*y))+weighted(90,fxCos(3*x));
    }
    int2 seam=cutSeam(p);
    return h+weighted(910,seam.y)-weighted(720,seam.x);
}
int4 tintLaminate(uint kind,int micro,int2 needle,int spots,int broad,int4 base){
    int hue=weighted(720,spots-FX/2)+weighted(280,broad-FX/2);
    int nap=weighted(kind==20u?480:180,broad-FX/2);
    int gain=weighted(kind==17u?190:(kind==19u?940:710),micro);
    int3 dye=int3(weighted(250,hue),weighted(20,hue),weighted(-210,hue));
    int3 mulColor=max(fxK(80),FX+gain+nap+dye);
    int stitch=FX+weighted(1040,needle.y)-weighted(260,needle.x);
    [unroll]for(uint i=0u;i<3u;i++)base[i]=fxMul(fxMul(base[i],mulColor[i]),stitch);
    base.w+=weighted(45,needle.x)+weighted(52,hue);
    return base;
}
