// The noise lattice, millimetre profiles and pigment factors are independent
// of atlas position. Heights are in units of the declared relief amplitude.
int anatomicalRelief(uint kind,int3 p,int pore,int detail,int phase,int3 n,int3 weave){
    int result=0;
    if(kind==10u){
        int h=fxK(550)-weighted(680,fxSmooth(420,820,pore))-weighted(190,detail);
        if(p.z>95*MM && abs(p.x)<21*MM && abs(p.y-1562*MM)<6*MM)
            h+=weighted(260,fxSin(phase+cycles(2*pore)));
        result=h;
    }else if(kind==11u)result=weighted(140,pore-FX/2);
    else if(kind==12u)result=detail-FX/2+weighted(190,pore-FX/2);
    else if(kind==13u){
        int3 w=modulate(n,n);w=modulate(w,w);
        int3 h=modulate(w,weave);
        result=unitRatio(h.x+h.y+h.z,w.x+w.y+w.z)+weighted(90,detail-FX/2);
    }else result=weighted(480,fxSmooth(220,530,pore))-fxK(280)+weighted(230,detail-FX/2);
    return result;
}
int scalpTilt(int3 xyz){
    // Ratios in the same units. Rescale to keep the root inside [0,1].
    int m=max(abs(xyz.x),max(abs(xyz.y),abs(xyz.z)));
    int tilt=0;
    if(m>0){
        int3 s=int3(unitRatio(xyz.x,m),unitRatio(xyz.y,m),unitRatio(xyz.z,m))>>1;
        tilt=azimuthTurns(int2(s.y,fxLength(s.x,s.z)));
    }
    return tilt;
}
int locksAngle(int3 p){
    int3 v=p-int3(0,1644,-5)*MM;
    // 80 is a common factor for the normalized ellipsoid.
    int3 scalp=int3(fxMul(v.x,116711068),fxMul(v.y,84546600),fxMul(v.z,88011625));
    int u=unitRatio(max(0,v.y),127*MM);
    int part=fxMul(um(6080),fxMul(fxMul(u,u),u));
    int theta=scalpTilt(scalp);
    int twist=fxK(700)-weighted(640,fxMul(theta,843314857))+weighted(180,fxSin(3*theta));
    return azimuthTurns(int2(scalp.z,scalp.x+part))-cycles(weighted(910,twist));
}
int3 eyeFinish(int2 d,int3 base,uint key){
    int r=eyeRadius(d),a=azimuthTurns(d);
    int radius=unitRatio(r,8*MM)*8;
    int fibers=polarNoise(a,32,weighted(370,radius),key);
    int3 iris=mixColor(pigment(int3(21,56,47)),pigment(int3(200,270,160)),fibers);
    int spoke=fxSin(ripple(a,109)+cycles(fxSin(2*cycles(radius))));
    iris=modulate(iris,fxK(740)+weighted(260,spoke)+weighted(160,fxSin(ripple(a,173))));
    iris=modulate(iris,FX-weighted(800,mmFade(4600,5700,r)));
    iris=mixColor(fxK(3),iris,mmFade(2150,2430,r));
    int upper=mmFade(300,5400,d.y+weighted(180,abs(d.x)));
    int canthus=mmFade(7000,16000,abs(d.x));
    base=mixColor(iris,modulate(base,pigment(int3(730,760,800))),mmFade(5850,6120,r));
    return modulate(base,modulate(FX-weighted(780,upper),FX-tint(int3(570,780,750),canthus)));
}
void organicFinish(uint kind,int3 p,int2 delta,int micro,int spots,int broad,int bend,
                   int thin,uint key,int dust,int follicles,inout int3 base,inout int rough){
    int grain=weighted(280,micro)+weighted(140,spots-FX/2)+weighted(180,broad-FX/2);
    if(kind==13u || kind==14u || kind==2u){
        grain+=weighted(330,micro)+weighted(270,spots-FX/2)+weighted(460,broad-FX/2)+weighted(290,dust);
        base=modulate(base,FX+tint(int3(270,95,-220),dust));
    }
    base=modulate(base,FX+modulate(kind==10u?fxK(310):FX,grain+tint(int3(110,-30,-130),spots-FX/2)));
    if(kind==10u){
        int2 xy=int2(abs(p.x),p.y);
        int front=mmFade(23000,70000,p.z);
        int cheek=fxMul(front,zone(xy,int2(46000,1602000),int2(26000,19000)));
        int orbit=fxMul(front,zone(xy,int2(32000,1626000),int2(25000,13000)));
        int tzone=fxMul(front,zone(xy,int2(0,1611000),int2(15000,30000))+zone(xy,int2(0,1666000),int2(55000,21000)));
        int chin=fxMul(front,zone(xy,int2(0,1543000),int2(59000,25000)));
        int u=unitRatio(max(0,xy.x-12*MM),45*MM);
        int browY=um(1642100)+fxMul(um(5100),fxSin(u>>1))-fxMul(um(2700),u);
        int brow=fxMul(front,fxMul(mmFade(11000,17000,xy.x),FX-mmFade(48000,58000,xy.x)));
        brow=fxMul(brow,FX-mmFade(1400,4500,abs(p.y-browY)+fxMul(um(1200),u)+fxMul(um(550),follicles-FX/2)));
        base=modulate(base,FX-weighted(910,brow));
        base=modulate(base,FX+tint(int3(140,-210,-140),cheek)+tint(int3(80,65,0),tzone)-tint(int3(240,330,250),orbit));
        int beard=min(FX,chin+fxMul(front,zone(xy,int2(52000,1566000),int2(17000,34000)))+
                    fxMul(front,zone(xy,int2(14000,1574000),int2(11000,4000))));
        base=modulate(base,FX-tint(int3(240,150,90),fxMul(beard,fxK(790)+weighted(380,follicles))));
        int3 v=p-int3(0,1644,-5)*MM;
        int3 scalp=int3(v.x,fxMul(v.y,91772805),fxMul(v.z,101296398));
        int a=azimuthTurns(scalp.zx);
        int s=fxSin(a),c=fxCos(a);s=fxMul(s,s);
        int edge=fxK(1510)-weighted(433,c)-weighted(190,fxMul(s,s))+weighted(220,max(-c,0));
        int root=edge-fxMul(scalpTilt(scalp),843314857);
        int hairline=fxMul(fxSmooth(-230,25,root+weighted(45,follicles-FX/2)),mmFade(1540000,1590000,p.y));
        base=mixColor(base,modulate(base,pigment(int3(90,65,45))),hairline);
        int2 arm=int2(abs(p.x)-190*MM,1384*MM-p.y);
        int along=fxMul(arm.x,74450574)+fxMul(arm.y,111675861);
        int across=fxMul(arm.x,-111675861)+fxMul(arm.y,74450574);
        int suede=fxMul(fxMul(mmFade(522000,526000,along),FX-mmFade(625000,627000,along)),
                        fxMul(mmFade(-51000,-47000,across),FX-mmFade(46000,49000,across)));
        base=mixColor(base,tint(int3(49,34,26),fxK(790)+weighted(400,follicles)),suede);
        rough+=weighted(180,suede);
        base=modulate(base,FX+tint(int3(110,-40,-65),fxMul(front,zone(xy,int2(9000,1594000),int2(17000,10000)))));
        int crease=fxMul(front,zone(xy,int2(30000,1616000),int2(19000,1700)));
        base=modulate(base,FX-weighted(190,crease));
        base=modulate(base,FX+tint(int3(100,-130,-110),thin));
        rough+=fxK(65)-weighted(105,tzone);
        int lineY=um(1562500)+fxMul(um(550),cupid(xy.x))-arcOffset(xy.x,1600);
        int lips=fxMul(front,FX-fxSmooth(640,1000,profileRadius(int2(xy.x,p.y-lineY+MM),int2(26*MM,um(7200)))));
        int lineMask=fxMul(fxMul(front,gaussian(p.y-lineY,um(960))),FX-mmFade(19000,26000,xy.x));
        int nostril=fxMul(front,zone(xy,int2(9000,1585000),int2(4200,1800)));
        base=modulate(base,mixColor(FX,pigment(int3(750,390,460)),lips));
        base=modulate(base,FX-weighted(930,max(lineMask,nostril)));
        rough-=weighted(110,lips);
    }else if(kind==11u)base=eyeFinish(delta,base,key);
    else if(kind==12u)base=modulate(base,FX+weighted(920,micro));
    else if(kind==14u){
        int wear=fxMul(clamp(weighted(1600,bend),0,FX),fxSmooth(220,740,broad));
        base=mixColor(base,pigment(int3(280,140,66)),weighted(620,wear));
        rough+=weighted(100,wear);
    }
}
