// Millimetre tissue profiles relative to the eye line.
int tissueHeight(int3 p,uint kind,int pore,int fine,int phase){
    int lip=fxMul(mmFade(84000,97000,p.z),FX-fxSmooth(660,1060,
                  profileRadius(p.xy+int2(0,65*MM),int2(27,9)*MM)));
    return kind==25u?weighted(410,pore-FX/2):fxK(280)-weighted(520,fxSmooth(410,780,pore))-weighted(170,fine)
        +weighted(320,fxMul(lip,fxSin(phase+cycles(weighted(1800,pore)))));
}
int3 stromaFinish(int2 d,int spots,uint key,int3 base){
    int r=eyeRadius(d),a=azimuthTurns(d);
    int radius=unitRatio(r,8*MM)*8;
    int stroma=polarNoise(a,51,weighted(420,radius),key);
    int3 iris=tint(int3(89,41,22),fxK(450)+weighted(890,stroma)+weighted(180,irisWave(a,radius,154)));
    iris=modulate(iris,FX-weighted(740,mmFade(4800,5890,r)));
    iris=mixColor(fxK(2),iris,mmFade(2340,2620,r));
    int canthus=mmFade(6700,15000,abs(d.x));
    // Reduce the phase to turns before adding the vein perturbation.
    int dy=fxMul(d.y,34178264),dx=fxMul(d.x,6835653);
    int wave=dy+dx;
    int phase=unitRatio(int(uint(abs(wave))%uint(MM))*(wave<0?-1:1),MM)+cycles(5*spots);
    int vein=FX-fxSmooth(40,210,abs(fxSin(phase)));
    int3 sclera=modulate(base,FX-tint(int3(170,420,480),fxMul(canthus,FX+weighted(600,vein))));
    base=mixColor(iris,sclera,mmFade(5460,6310,r));
    // Quadratic lid occlusion. The fade is constant beyond its upper end.
    int x=unitRatio(d.x,1024*MM);
    int curve=fxMul(1258291200,fxMul(x,x));
    return modulate(base,FX-weighted(520,mmFade(2600,5600,d.y+curve)));
}
void tissueFinish(uint kind,int3 p,int2 delta,int spots,int broad,int thin,uint key,inout int3 base,inout int rough){
    if(kind==25u){base=stromaFinish(delta,spots,key,base);return;}
    int2 q=int2(abs(p.x),p.y);
    int f=mmFade(46000,82000,p.z);
    int cheek=fxMul(f,zone(q,int2(43000,-23000),int2(28000,24000)));
    int eye=fxMul(f,zone(q,int2(34000,-1000),int2(24000,12000)));
    int t=fxMul(f,zone(q,int2(1000,-13000),int2(15000,32000))+zone(q,int2(0,36000),int2(50000,24000)));
    int ear=fxMul(fxMul(mmFade(73000,86000,q.x),mmFade(-62000,-39000,q.y)),FX-mmFade(7000,17000,q.y));
    int flush=fxMul(cheek,mmFade(12000,29000,-q.y))+weighted(710,fxMul(f,zone(q,int2(5000,-33000),int2(18000,14000))))+weighted(680,ear);
    int lidBlend=fxMul(f,zone(q,int2(36000,-12000),int2(24000,10000)));
    int bow=cupid(q.x);
    int y=q.y+um(65500)-fxMul(um(190),bow)+arcOffset(q.x,200);
    int lip=fxMul(f,FX-fxSmooth(770,1080,profileRadius(int2(q.x,y),
            int2(um(23900),y>0?um(8940)+fxMul(um(820),bow):um(11100)))));
    int seam=fxMul(fxMul(f,gaussian(y,um(810))),FX-mmFade(19000,23500,q.x));
    int nostril=fxMul(f,zone(q-int2(0,weighted(90,q.x-um(11100))),int2(11100,-42200),int2(5100,1210)));
    int thinRegion=ear+max(nostril,lip);
    base=modulate(base,FX+tint(int3(45,-51,-35),flush)-tint(int3(64,85,93),eye)+tint(int3(55,-44,-47),fxMul(thin,min(FX,thinRegion))));
    base=modulate(base,FX+tint(int3(22,68,68),lidBlend));
    base=modulate(base,FX+weighted(120,broad-FX/2)+tint(int3(120,68,37),spots-FX/2));
    base=modulate(base,mixColor(FX,pigment(int3(960,562,630)),lip));
    base=modulate(base,FX-max(weighted(490,seam),weighted(690,nostril)));
    base=modulate(base,FX-weighted(130,fxMul(zone(q,int2(22600,-65700),int2(2300,1450)),f)));
    base=modulate(base,FX-weighted(105,fxMul(f,zone(q,int2(21000,-66000),int2(12000,9000)))));
    int lid=unitRatio(q.x-um(31500),15*MM);
    int lid2=fxMul(lid,lid);
    uint radicand=uint(FX-lid2);
    int root=rootCode(uint2(radicand<<27,radicand>>5));
    int shape=fxMul(root,FX-weighted(480,lid2));
    int margin=fxMul(um(510),lid)+fxMul(um(4570),shape);
    int water=fxMul(um(510),lid)-fxMul(um(3620),shape);
    int contact=fxMul(f,FX-fxSmooth(830,1000,abs(lid)));
    base=modulate(base,FX-weighted(660,fxMul(contact,gaussian(p.y-margin,um(750)))));
    base=modulate(base,FX+tint(int3(60,-290,-240),fxMul(contact,gaussian(p.y-water,um(720)))));
    int x=unitRatio(q.x,1024*MM);
    int under=FX-mmFade(-7000,6000,q.y+103*MM-fxMul(1363148800,fxMul(x,x)));
    base=modulate(base,FX-weighted(270,fxMul(under,fxMul(FX-mmFade(36000,81000,p.z),mmFade(-174000,-116000,p.y)))));
    int fold=gaussian(p.y-margin-um(2200)-fxMul(um(240),lid),um(610));
    base=modulate(base,FX-weighted(210,fxMul(contact,fxMul(fold,fxSmooth(-910,20,lid)))));
    base=modulate(base,FX-weighted(160,fxMul(zone(q,int2(17800,900),int2(3800,2350)),f)));
    rough-=weighted(95,t)+weighted(126,lip);
}
