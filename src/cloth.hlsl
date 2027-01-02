// Distance from the cut in millimetres, stitch repeat in turns.
int2 doubleNeedle(YarnPoint p) {
    int d=min(abs(p.cut-fxK(3300)),abs(p.cut-fxK(6700)));
    int groove=FX-fxSmooth(190,920,d);
    int stitch=FX-fxSmooth(250,460,abs(p.lockPhase-FX/2));
    int thread=fxMul(FX-fxSmooth(120,480,d),stitch);
    return int2(thread,groove);
}
int knit(YarnPoint p,uint kind,bool rib) {
    int x=p.phase.x,y=p.phase.y;
    int wave=fxSin(y+cycles(weighted(730,fxSin(x))));
    int jersey=weighted(160,fxCos(2*x+cycles(weighted(1700,wave))))
              +weighted(220,fxCos(y+cycles(weighted(870,fxSin(x)))));
    int diagonal=weighted(260,fxCos(x-y))
                +weighted(105,fxCos(2*x+cycles(weighted(940,fxSin(y)))));
    int cloth=rib?weighted(410,fxCos(scaledCycles(p.cell.x,x,69u)))+weighted(500,jersey)
                 :(kind==15u?jersey:diagonal);
    int2 seam=doubleNeedle(p);
    return cloth+weighted(980,seam.x)-weighted(630,seam.y);
}
