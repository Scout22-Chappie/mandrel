// Fixed metric coordinates use metres. Surface effects with small
// variance are evaluated in millimetres to retain significant low bits.
static const uint2 TAU_G=uint2(1216271633u,6u);
uint2 k(int thousandths){
    uint n=uint(abs(thousandths)),r=n%1000u;
    uint2 v=uint2(4294967u*r+(296u*r+500u)/1000u,n/1000u);
    return thousandths<0?gneg(v):v;
}
G3 k3(int x,int y,int z){return g3(k(x),k(y),k(z));}
uint2 gain(int a,uint2 v){return gmul(k(a),v);}
G3 gain(int a,G3 v){return gmul(k(a),v);}
uint2 ramp(int a,int b,uint2 x){return gsmooth(k(a),k(b),x);}
uint2 invertG(uint2 x){return gsub(GONE,x);}
uint2 centered(uint2 x){return gsub(x,GHALF);}
uint2 fracG(uint2 x){return uint2(x.x,0);}
uint2 roundG(uint2 x){
    bool up=x.x>2147483648u||(x.x==2147483648u&&(x.y&1u)!=0u);
    return uint2(0,x.y+uint(up));
}
int nearestInt(uint2 x){return int(roundG(x).y);}
G3 xz(G3 p){return g2(p.x,p.z);}
G3 yx(G3 p){return g2(p.y,p.x);}
G3 yz(G3 p){return g2(p.y,p.z);}
G3 gY(){return g2(GZERO,GONE);}
G3 gX(){return g2(GONE,GZERO);}
G3 normalized(G3 a){return gdiv(a,glength(a));}
G3 fromFX3(int3 a){return g3(gfromFX(a.x),gfromFX(a.y),gfromFX(a.z));}
int3 toFX3(G3 v){return int3(toFX(v.x),toFX(v.y),toFX(v.z));}
int3 locationCode(G3 v){
    v=gmul(v,gi(100000000));
    return int3(nearestInt(v.x),nearestInt(v.y),nearestInt(v.z));
}
uint2 turnG(uint2 x,uint2 y){
    uint2 m=gmax(gabs(x),gabs(y));
    uint2 angle=GZERO;
    if(any(m)){
        int2 v=int2(toFX(gdiv(x,m)),toFX(gdiv(y,m)));
        int t=polarTurn(v);
        angle=uint2(uint(t)<<1,uint(t>>31));
    }
    return angle;
}
uint2 gcos(uint2 turns){return gfromFX(fxCos(phaseG(turns)));}
uint2 gsin(uint2 turns){return gfromFX(fxSin(phaseG(turns)));}
uint2 stamp(G3 local,uint id){
    Program mat=programs[id];
    uint2 value=GZERO;
    if(mat.letters){
        G3 origin=gread3(mat.centerHeight),right=gread3(mat.rightDepth),up=gread3(mat.upRadius);
        G3 d=gsub(local,origin),outward=gcross(right,up);
        uint2 height=gread(mat.centerHeight.w);
        uint group=0;
        uint2 distance=gabs(gdot(d,outward));
        if(mat.repeats!=0){
            bool ring=mat.repeats<0;
            G3 along=right,vertical=up;
            if(!ring){along=gcross(gY(),outward);vertical=outward;}
            uint2 radius=glength(xz(origin));
            uint2 delta=gsub(glength(xz(local)),radius);
            distance=gabs(ring?d.y:delta);
            uint2 angle=turnG(gdot(local,vertical),gdot(local,along));
            uint slots=uint(abs(mat.repeats))*mat.labels;
            uint2 at=gmul(angle,gi(int(slots)));
            group=uint(nearestInt(at)+int(slots))%mat.labels;
            uint2 arc=gmul(gsub(at,roundG(at)),gdiv(TAU_G,gi(int(slots))));
            G3 rise=g2(GZERO,d.y);
            if(ring)rise=gmul(up,delta);
            d=gadd(gmul(along,gmul(radius,arc)),rise);
        }
        if(!lessG(gain(400,height),distance)){
            uint span=lettering[id].spans[group];
            int width=int(span&65535u)*12;
            G3 cell=gmul(gdiv(g2(gdot(d,right),gneg(gdot(d,up))),height),gi(14));
            cell=gadd(cell,g2(gi((width>>1)-1),gi(7)));
            if(cell.x.y<uint(width)&&cell.y.y<14u){
                uint col=cell.x.y/12u;
                uint letter=col+(span>>16);
                cell.x.y-=col*12u;
                uint2 nearest=gi(10);
                [loop]for(uint i=0;i<12u;i++){
                    uint seg=(lettering[id].glyphs[letter*6+i/2]>>((i%2)*16))&65535u;
                    if(!seg)break;
                    G3 a=g2(gi((seg>>4)&15),gi(seg&15)),b=g2(gi(seg>>12),gi((seg>>8)&15));
                    G3 edge=gsub(b,a),p=gsub(cell,a);
                    uint2 t=gunit(gdiv(gdot(p,edge),gdot(edge,edge)));
                    nearest=gmin(nearest,glength(gsub(p,gmul(edge,t))));
                }
                value=invertG(ramp(480,1120,nearest));
            }
        }
    }
    return value;
}
uint2 graduation(G3 p,uint id){
    Program mat=programs[id];
    uint2 value=GZERO;
    if(mat.marks){
        G3 spec=gread3(mat.graduation);
        uint2 count=gi(int(mat.marks));
        uint2 unit=fracG(gsub(turnG(p.x,gneg(p.z)),gdiv(spec.x,TAU_G)));
        uint2 u=gmul(unit,count),index=roundG(u);
        bool major=index.y%mat.majorEvery==0;
        uint2 x=gdiv(gmul(gmul(gabs(gsub(u,index)),TAU_G),gread(mat.upRadius.w)),count);
        uint2 y=gdiv(gsub(p.y,spec.y),spec.z);
        uint2 width=gain(major?600:360,gread(mat.graduation.w));
        if(!negG(y))value=gmul(invertG(gsmooth(gain(600,width),gain(1400,width),x)),
                            invertG(ramp(major?940:460,major?1000:520,y)));
    }
    return value;
}
uint2 braid(G3 coord){
    uint2 offset=gain(860,coord.y);
    uint2 x=gadd(coord.x,offset),y=gsub(coord.x,offset);
    int a=phaseG(x)-FX/2,b=phaseG(y)-FX/2;
    int u=FX-4*fxMul(a,a)+weighted(95,fxCos(3*a));
    int v=FX-4*fxMul(b,b)+weighted(95,fxCos(3*b));
    return gfromFX(((x.y+y.y)&1u?v:u)-fxK(600)+weighted(160,min(u,v)));
}
int twillAt(G3 sheet){
    G3 tile=gmul(g2(gadd(sheet.x,sheet.y),gsub(sheet.x,sheet.y)),uint2(3037000500u,0));
    return twillCode(gridG(tile).xy,phaseG(tile).xy);
}
int noiseAt(G3 p,uint key){return noiseCode(gridG(p),phaseG(p),key);}
int reliefCode(G3 p,Program mat,uint key,G3 localN,bool grip){
    uint kind=mat.finish.x.whole.x;
    int h=0;
    if(kind!=0){
        uint2 pitch=gread(mat.finish.y);
        G3 q=gdiv(p,pitch);
#ifdef FAUNA
        if(kind>=27){
            uint2 carrier=GZERO;
            if(kind==28)carrier=gadd(q.x,gadd(gain(320,q.z),gain(45,q.y)));
            if(kind==30)carrier=gdiv(gain(560,q.z),TAU_G);
            if(kind==31)carrier=gdiv(gadd(gmul(q.x,gi(6)),q.z),TAU_G);
            h=faunaHeight(phaseG(q),gridG(q),toFX3(localN),kind,noiseAt(gmul(q,gi(3)),key),phaseG(carrier));
        }else
#endif
#ifdef TISSUE
        if(kind==24||kind==25){
            h=tissueHeight(locationCode(p),kind,noiseAt(q,key),noiseAt(gain(2400,q),key+15),
                phaseG(gdiv(gain(5700,q.x),TAU_G)));
        }else
#endif
#ifdef LAMINATE
        if(kind>=19&&kind<=22)h=weighted(380,noiseAt(gain(1850,q),key)-FX/2);
        else if(kind==17||kind==18)h=poreHeight(noiseAt(gain(2550,q),key),noiseAt(q,key+23),kind);
        else
#endif
#ifdef KNIT
        if(kind==15||kind==16)h=0;
        else
#endif
#ifdef ORGANIC
        if(kind>=10){
            int3 loc=locationCode(p);
            int detail=0;int3 weave=0;
            if(kind==10)detail=noiseAt(gain(2700,q),key+27);
            else if(kind==12){
                int a=locksAngle(loc);
                detail=noiseAt(g3(gmul(gfromFX(fxCos(a)),gi(167)),gmul(gfromFX(fxSin(a)),gi(167)),gmul(p.y,gi(27))),key);
            }else if(kind==13){
                detail=noiseAt(gain(4300,q),key+11);
                weave=int3(twillAt(yz(q)),twillAt(xz(q)),twillAt(yx(q)));
            }else if(kind!=11)detail=noiseAt(gain(3200,q),key+4);
            h=anatomicalRelief(kind,loc,noiseAt(q,key),detail,phaseG(gdiv(gmul(q.x,gi(5)),TAU_G)),toFX3(localN),weave);
        }else
#endif
        if(kind==1)h=noiseAt(q,key)-FX/2;
        else if(kind==2){
            G3 axis=q;
            if(grip)axis=g3(q.y,q.x,q.z);
            else if(lessG(k(900),gabs(localN.x)))axis=g3(q.z,q.y,q.x);
            G3 grain=gmul(axis,k3(62,3170,3170));
            int coarse=noiseAt(grain,key);
            int fine=noiseAt(gmul(grain,k3(1790,2430,2430)),key+19);
            int hair=noiseAt(gmul(grain,k3(3230,4570,4570)),key+47);
            h=weighted(520,coarse)+weighted(310,fine)+weighted(170,hair)-FX/2;
        }else if(kind==8){
            if(lessG(gabs(localN.y),k(980)))h=weighted(280,noiseAt(gain(1700,q),key)-FX/2);
            else{
                G3 track=g3(glength(xz(q)),gain(24,q.x),gain(24,q.z));
                h=weighted(480,noiseAt(gmul(track,k3(2380,1000,1000)),key))
                +weighted(390,noiseAt(gmul(track,k3(4390,1730,1730)),key+31))
                +weighted(130,noiseAt(gmul(track,k3(650,240,240)),key+19))-FX/2;
            }
        }else if(kind==7){
            uint2 v=gadd(glength(xz(q)),q.y);
            h=weighted(650,noiseAt(g3(gmul(v,gi(2)),gain(60,q.x),gain(60,q.z)),key)-FX/2)+weighted(170,fxSin(phaseG(v)));
        }else if(kind==3){
            if(grip){
                uint2 count=roundG(gdiv(gmul(TAU_G,gread(mat.upRadius.w)),pitch));
                uint2 phase=gmul(turnG(p.x,p.z),count);
                h=2*min(abs(phaseG(gadd(phase,q.y))-FX/2),abs(phaseG(gsub(phase,q.y))-FX/2))-fxK(350);
            }
        }else if(kind==4){
            int d=abs(phaseG(gadd(glength(xz(q)),q.y))-FX/2);
            h=fxSmooth(20,220,d)-FX;
        }else if(kind==6){
            G3 w=gmul(localN,localN);
            w=gmul(w,gmul(w,w));
            G3 sampleHeight=fromFX3(int3(twillAt(yz(q)),twillAt(xz(q)),twillAt(yx(q))));
            h=toFX(gdiv(gdot(w,sampleHeight),gadd(w.x,gadd(w.y,w.z))))+weighted(40,noiseAt(gmul(q,gi(13)),key));
        }else if(kind!=9){
            uint2 u=gadd(q.x,q.y),v=gsub(q.z,q.y);
            h=weighted(350,fxCos(phaseG(((u.y+v.y)&1u)?v:u)));
        }
    }
    return h;
}

int scratchLine(G3 tile,uint key){
    uint h=hash(tile.x.y*123457u+tile.y.y+key);
    int t=randomCode(h+1);
    int2 axis=int2(fxCos(t),fxSin(t));
    int2 p=phaseG(tile).xy-FX/2+int2(weighted(240,randomCode(h+2)-FX/2),weighted(240,randomCode(h+3)-FX/2));
    int x=fxMul(p.x,axis.x)+fxMul(p.y,axis.y);
    int d=abs(fxMul(axis.x,p.y)-fxMul(axis.y,p.x)+fxMul(fxMul(x,x),weighted(240,randomCode(h+4)-FX/2)));
    int len=fxK(110)+weighted(260,randomCode(h+5));
    int end=weighted(480,len);
    int u=unitRatio(clamp(abs(x)-end,0,len-end),len-end);
    // The short side has width 15/1000. Its reciprocal does not fit Q4.27.
    int across=unitRatio(clamp(d-fxK(2),0,fxK(17)-fxK(2)),fxK(17)-fxK(2));
    return fxMul(fxMul(FX-cubicCode(across),FX-cubicCode(u)),fxSmooth(480,970,randomCode(h)));
}
int scratchMask(G3 p,uint key){
    G3 a=g2(gadd(p.x,gain(300,p.z)),gadd(gsub(p.z,gain(300,p.x)),gain(590,p.y)));
    G3 b=g2(gadd(p.y,gain(450,p.z)),gadd(gsub(p.x,gain(430,p.y)),gain(370,p.z)));
    return max(scratchLine(gmul(a,gi(49)),key),weighted(720,scratchLine(gmul(b,gi(103)),key+7)));
}
struct Footprint {uint2 a,b,c,d;int center,scratch,tick,decal;};
Footprint surfaceTaps(G3 p,G3 dT,G3 dB,uint id,uint key,bool printFace,G3 localN,bool grip){
    Program mat=programs[id];
    Footprint result=(Footprint)0;
    uint2 wear=gread(mat.patina.y);
    [loop]for(uint i=0;i<5;i++){
        G3 v=p;
        if(i==0)v=gadd(p,dT);
        if(i==1)v=gsub(p,dT);
        if(i==2)v=gadd(p,dB);
        if(i==3)v=gsub(p,dB);
        int relief=reliefCode(v,mat,key,localN,grip);
        uint2 tick=GZERO,decal=GZERO;
        if(grip)tick=graduation(v,id);
        if(printFace)decal=stamp(v,id);
        int scratch=0;
        if(any(wear))scratch=fxMul(toFX(wear),scratchMask(v,key+81));
        if(i==4u){
            result.center=relief;result.scratch=scratch;result.tick=toFX(tick);result.decal=toFX(decal);
        }else{
            // Heights are accumulated in metres on the Q31.32 lattice.
            uint2 h=gmul(gfromFX(relief),gread(mat.finish.z));
            if(grip)h=gsub(h,gmul(gread(mat.markInk.w),tick));
            if(any(wear))h=gsub(h,gmul(uint2(292058u,0),gfromFX(scratch)));
            if(printFace)h=gsub(h,gmul(gread(mat.rightDepth.w),decal));
            result.a=result.b;result.b=result.c;result.c=result.d;result.d=h;
        }
    }
    return result;
}
int laminate(G3 p,uint axis,uint key){
    uint2 pos=axis==0?p.x:axis==1?p.y:p.z;
    uint2 phase=gadd(gdiv(gmul(pos,gi(1000)),k(410)),gain(95,gnoise(gmul(p,gi(590)),key)));
    int bundle=fxCos(phaseG(phase));
    int resin=fxSmooth(480,1000,bundle);
    return weighted(480,fxCos(phaseG(gain(250,phase))))+weighted(290,bundle)-weighted(460,resin)
        +weighted(230,noiseAt(gmul(p,gi(6300)),key+7)-FX/2);
}
G3 transformG(Matrix m,G3 v){
    return gadd(gadd(gmul(gread3(m.col[0]),v.x),gmul(gread3(m.col[1]),v.y)),gmul(gread3(m.col[2]),v.z));
}
G3 flowDirection(uint id,G3 local,G3 T,G3 B){
    G3 spec=gread3(programs[id].flow),axis=gX();
    if(spec.x.y==2)axis=g3(local.x,GZERO,local.z);
    if(spec.x.y==3)axis=g3(gneg(local.z),GZERO,local.x);
    G3 d=gX();
    if(any(spec.x))d=g2(gdot(axis,transformG(worldToLocal[id],T)),gdot(axis,transformG(worldToLocal[id],B)));
    uint2 len=glength(d);
    G3 flow=gX();
    if(lessG(uint2(4,0),len))flow=g3(gdiv(d.x,len),gdiv(d.y,len),spec.y);
    return flow;
}
G3 fixedWeights(PackedFace face,uint2 uv){
    uint3 b=footprintWeights(cornerUV(face,0),cornerUV(face,1),cornerUV(face,2),int2(uv));
    return g3(uint2(b.x<<1,b.x>>31),uint2(b.y<<1,b.y>>31),uint2(b.z<<1,b.z>>31));
}
G3 mixCorners(G3 a,G3 b,G3 c,G3 w){
    return gadd(gmul(a,w.x),gadd(gmul(b,w.y),gmul(c,w.z)));
}
G3 yarnAt(Wide2 v,uint2 cut){return g3(gread(v.x),gread(v.y),cut);}
G3 deltaTap(G3 b,G3 c,G3 axis,PackedFace f,uint2 stepM){
    return gmul(gadd(gmul(b,gdot(axis,readPoint(f.du))),gmul(c,gdot(axis,readPoint(f.dv)))),stepM);
}
#ifdef TEXTILE
void fabricFootprint(PackedFace f,G3 cuts,G3 bary,G3 T,G3 B,uint2 stepM,uint2 pitch,bool woven,out YarnPoint taps[5]){
    G3 divisor=g3(pitch,pitch,GONE);
    G3 a=gdiv(yarnAt(f.yarn[0],cuts.x),divisor);
    G3 b=gdiv(yarnAt(f.yarn[1],cuts.y),divisor);
    G3 c=gdiv(yarnAt(f.yarn[2],cuts.z),divisor);
    G3 center=mixCorners(a,b,c,bary);
    G3 dt=deltaTap(gsub(b,a),gsub(c,a),T,f,stepM);
    G3 db=deltaTap(gsub(b,a),gsub(c,a),B,f,stepM);
    [loop]for(uint i=0;i<5;i++){
        G3 v=center;
        if(i==1)v=gadd(v,dt);
        if(i==2)v=gsub(v,dt);
        if(i==3)v=gadd(v,db);
        if(i==4)v=gsub(v,db);
        taps[i].cell=gridG(v).xy;
        taps[i].phase=phaseG(v).xy;
        taps[i].cut=toFX(gmin(gi(8),gmax(gi(-8),v.z)));
        uint2 repeat=gmul(gadd(v.x,woven?gain(420,v.y):v.y),pitch);
        taps[i].lockPhase=phaseG(gdiv(repeat,woven?k(3080):k(3150)));
    }
}
#endif


// exp(-x*x/2) by range reduction. Above seven standard deviations
// the entire term rounds to zero even at the Q31.32 output scale.
uint2 gaussian(uint2 x){
    uint2 result=GZERO;
    if(lessG(x,gi(7))){
        uint2 u=gmul(gmul(x,x),uint2(8388608u,0));
        uint2 a=uint2(106522u,0);
        a=gsub(uint2(852176u,0),gmul(u,a));
        a=gsub(uint2(5965232u,0),gmul(u,a));
        a=gsub(uint2(35791394u,0),gmul(u,a));
        a=gsub(uint2(178956971u,0),gmul(u,a));
        a=gsub(uint2(715827883u,0),gmul(u,a));
        a=gsub(GHALF,gmul(u,a));
        a=invertG(gmul(u,a));
        result=invertG(gmul(u,a));
        [loop]for(int i=0;i<8;i++)result=gmul(result,result);
    }
    return result;
}
uint2 edgeBend(PackedFace f,G3 bends,G3 bary,G3 P,uint key,out G3 erosionSlope,out uint2 ridge){
    G3 gu=readPoint(f.du),gv=readPoint(f.dv);
    G3 dist=gdiv(bary,g3(glength(gadd(gu,gv)),glength(gu),glength(gv)));
    uint2 width=gread(raw_edgeWidth);
    G3 unit=gdiv(gmin(dist,width),width);
    G3 weight=gsub(GONE,gmul(gmul(unit,unit),gsub(gi(3),gmul(unit,gi(2)))));
    uint2 bend=gdot(bends,weight);
    erosionSlope=(G3)0;ridge=GZERO;
    [loop]for(uint i=0;i<f.creaseCount;i++){
        PackedCrease edge=creases[f.firstCrease+i];
        G3 d=gsub(P,readPoint(edge.origin)),delta=readPoint(edge.delta);
        uint2 lengthEdge=glength(delta);
        G3 axis=gdiv(delta,lengthEdge);
        uint2 t=gmin(lengthEdge,gmax(gdot(axis,d),GZERO));
        G3 radial=gsub(d,gmul(axis,t));
        uint2 distance=glength(radial),localBend=gread(edge.bend);
        uint2 sharp=gmul(localBend,invertG(gsmooth(GZERO,width,distance)));
        if(lessG(gabs(bend),gabs(sharp)))bend=sharp;
        if(lessG(GZERO,localBend)&&lessG(distance,gadd(gain(700,width),gmul(gi(2),f.texel)))){
            uint2 u=gdot(P,axis);
            uint2 grain=gnoise(g2(gmul(gi(610),u),gmul(gi(12400),distance)),key+39);
            uint2 sigma=gmul(width,gadd(k(166),gain(31,grain)));
            uint2 spread=glength(g2(sigma,gmul(f.texel,uint2(1753413056u,0))));
            uint2 x=gdiv(distance,spread);
            uint2 brushing=gnoise(g2(gmul(gi(196),u),gmul(gi(3620),distance)),key+92);
            uint2 grainMask=gadd(k(840),gadd(gain(60,grain),gain(100,brushing)));
            uint2 mask=gmul(gmul(gdiv(sigma,spread),gaussian(x)),gmul(grainMask,gunit(gain(2200,localBend))));
            if(lessG(ridge,mask)){
                ridge=mask;
                uint2 factor=gmul(gadd(k(60),gain(140,grain)),gmul(x,mask));
                erosionSlope=gmul(gdiv(radial,gmax(distance,gread(raw_epsilon))),factor);
            }
        }
    }
    return bend;
}
int3 mulRGB(int3 a,int3 b){return int3(fxMul(a.x,b.x),fxMul(a.y,b.y),fxMul(a.z,b.z));}
int3 blendRGB(int3 a,int3 b,int t){return a+mulRGB(b-a,t);}
int3 tint(int x,int y,int z){return int3(fxK(x),fxK(y),fxK(z));}
G3 unitRGB(int3 v){return fromFX3(clamp(v,0,FX));}
bool photoVisible(G3 start,G3 dir,uint2 len,uint part,uint face){
    Hit hit=traceMesh(start,dir,len,ASSEMBLY_RAY,part,face);
    return hit.face==MISS;
}
AtlasSample atlasBase(uint address,uint2 pixel,uint2 uv){
    uint idx=address-1;
    PackedFace f=faces[idx];
    uint id=f.part;
    Program mat=programs[id];
    uint key=mat.seed^seed;
    uint kind=mat.finish.x.whole.x;
    G3 bary=fixedWeights(f,uv);
    G3 a=gread3(f.posU[0]),b=gread3(f.posU[1]),c=gread3(f.posU[2]);
    G3 P=mixCorners(a,b,c,bary);
    G3 geom=readPoint(f.geometric);
    G3 N=normalized(mixCorners(gread3(f.normalV[0]),gread3(f.normalV[1]),gread3(f.normalV[2]),bary));
    G3 tangent=mixCorners(gread3(f.tangent[0]),gread3(f.tangent[1]),gread3(f.tangent[2]),bary);
    uint2 hand=gdot(g3(gread(f.tangent[0].w),gread(f.tangent[1].w),gread(f.tangent[2].w)),bary);
    G3 T=normalized(gsub(tangent,gmul(N,gdot(N,tangent)))),B=gcross(N,T);
    if(negG(hand))B=gneg(B);
    Matrix m=worldToLocal[id];
    G3 local=gadd(transformG(m,P),gread3(m.col[3]));
#ifdef ORGANIC
    G3 rayPoint=gadd(a,gadd(gmul(gsub(b,a),gadd(gain(970,bary.y),k(10))),gmul(gsub(c,a),gadd(gain(970,bary.z),k(10)))));
#else
    G3 rayPoint=gmix(P,gmul(gadd(a,gadd(b,c)),uint2(1431655765u,0)),uint2(858993u,0));
#endif
    uint2 cage=gread(mat.cage);
    Hit thickness,high;
    int ao=toFX(querySurface(rayPoint,geom,N,cage,idx,id,key+pixel.x+size*pixel.y,thickness,high));
    uint2 coverage=thickness.face==MISS?k(250):GONE;
    G3 cuts=readPoint(f.bend),bends=cuts;
#ifdef KNIT
    if(kind==15||kind==16)bends=(G3)0;
#endif
#ifdef LAMINATE
    if(kind>=19&&kind<=22)bends=(G3)0;
#endif
    G3 erosion;
    uint2 crest;
    uint2 edge=edgeBend(f,bends,bary,P,key,erosion,crest);
    uint2 curve=gmul(gread(f.curvature),gread(raw_edgeWidth));
    if(lessG(gabs(edge),gabs(curve)))edge=curve;
    uint2 gradient=gdiv(gsub(P.y,gread(raw_minY)),gread(raw_extentY));
    G3 detailN=N;
    if(any(cage)){
        if(high.face==MISS)coverage=GZERO;
        else{
            PackedHighNormals nh=highNormals[high.face];
            G3 w=g3(invertG(gadd(high.u,high.v)),high.u,high.v);
            detailN=normalized(mixCorners(readPoint(nh.n[0]),readPoint(nh.n[1]),readPoint(nh.n[2]),w));
        }
    }
    G3 projected=g3(gdot(detailN,T),gdot(detailN,B),gdot(detailN,N));
    uint2 stepM=uint2(322123u,0);
    G3 localT=transformG(m,T),localB=transformG(m,B);
    G3 dT=gmul(localT,stepM),dB=gmul(localB,stepM);
    G3 printN=gcross(gread3(mat.rightDepth),gread3(mat.upRadius));
    G3 localN=normalized(gcross(normalized(transformG(m,gsub(b,a))),normalized(transformG(m,gsub(c,a)))));
    uint2 gripValue=gread(f.grip);
    bool grip=lessG(GZERO,gripValue);
    bool printFace=mat.letters>0&&(mat.repeats>0?any(gripValue):lessG(GHALF,gdot(localN,printN)));
    bool ground=kind==8&&f.recess==0&&lessG(k(980),gabs(localN.y));
    if(kind==6)localN=normalized(gcross(localT,localB));
    Footprint taps=surfaceTaps(local,dT,dB,id,key,printFace,localN,grip);
    uint2 dhT=gsub(taps.a,taps.b),dhB=gsub(taps.c,taps.d);
    uint2 pitch=gread(mat.finish.y),amp=gread(mat.finish.z);
    int braidHeight=0;
    if(kind==9){
        G3 p0=yarnAt(f.yarn[0],GZERO),p1=yarnAt(f.yarn[1],GZERO),p2=yarnAt(f.yarn[2],GZERO);
        G3 du=gsub(p1,p0),dv=gsub(p2,p0);
        if(any(du.x)||any(du.y)){
            G3 yarn=gdiv(mixCorners(p0,p1,p2,bary),pitch);
            G3 dt=gdiv(deltaTap(du,dv,T,f,stepM),pitch),db=gdiv(deltaTap(du,dv,B,f,stepM),pitch);
            braidHeight=toFX(braid(yarn));
            dhT=gadd(dhT,gmul(amp,gsub(braid(gadd(yarn,dt)),braid(gsub(yarn,dt)))));
            dhB=gadd(dhB,gmul(amp,gsub(braid(gadd(yarn,db)),braid(gsub(yarn,db)))));
        }
    }
    if(kind==8&&!ground){dhT=gain(120,dhT);dhB=gain(120,dhB);}
#ifdef KNIT
    int threadMask=0;
    if(kind==15||kind==16){
        YarnPoint knitPoints[5];
        fabricFootprint(f,cuts,bary,T,B,stepM,pitch,false,knitPoints);
        int4 values=sampleKnit(knitPoints,kind,any(gripValue));
        dhT=gmul(amp,gfromFX(values.x));dhB=gmul(amp,gfromFX(values.y));
        braidHeight=values.z;threadMask=values.w;
    }
#endif
#ifdef LAMINATE
    int2 needle=0;
    if(kind>=19&&kind<=22){
        YarnPoint weave[5];
        fabricFootprint(f,cuts,bary,T,B,stepM,pitch,true,weave);
        int3 woven=sampleWoven(weave,kind,needle);
        dhT=gadd(dhT,gmul(amp,gfromFX(woven.x)));dhB=gadd(dhB,gmul(amp,gfromFX(woven.y)));
        braidHeight=woven.z;
    }
#endif
    int plies=0;
    if(f.recess>=2){
        uint axis=f.recess-2;
        int4 deltas=0;
        [loop]for(uint i=0;i<5;i++){
            G3 pointLocal=local;
            if(i==1)pointLocal=gadd(local,dT);
            if(i==2)pointLocal=gsub(local,dT);
            if(i==3)pointLocal=gadd(local,dB);
            if(i==4)pointLocal=gsub(local,dB);
            int tone=laminate(pointLocal,axis,key);if(i==0)plies=tone;else deltas=int4(deltas.yzw,tone);
        }

        dhT=gmul(uint2(60130u,0),gfromFX(deltas.x-deltas.y));
        dhB=gmul(uint2(60130u,0),gfromFX(deltas.z-deltas.w));
    }
    G3 slope=gadd(gdiv(g2(dhT,dhB),shiftWide(stepM)),gmul(gread(mat.patina.x),g2(gdot(T,erosion),gdot(B,erosion))));
    G3 tn=normalized(gsub(projected,slope));
    if(!lessG(GZERO,projected.z))coverage=GHALF;


    int3 base=toFX3(gread3(mat.baseMetal));
    int metal=toFX(gread(mat.baseMetal.w));
    int rough=toFX(gread(mat.emissionRough.w));
    int micro=taps.center+braidHeight;
    int spots=noiseAt(gmul(local,gi(330)),key+23);
    int broad=noiseAt(gmul(local,gi(78)),key+12);
    int bend=toFX(gmax(gneg(GONE),gmin(edge,GONE))),ridge=toFX(crest);
    int exposed=max(fxMul(toFX(gread(mat.patina.x)),ridge),toFX(gread(f.brightCut)));
    int crevice=clamp(FX-ao+max(-bend,0),0,FX);
    int patina=toFX(gread(mat.patina.z));
    int dirt=fxMul(fxMul(patina,clamp(weighted(1500,crevice)+weighted(180,FX-toFX(gradient)),0,FX)),spots);
    int oil=fxMul(fxMul(toFX(gread(mat.patina.w)),crevice),broad);
    int oxide=fxMul(fxMul(toFX(gread(mat.oxide)),metal),fxMul(max(0,bend)+crevice,fxSmooth(270,730,spots)));
    uint2 radius=gread(raw_aoRadius);
    uint2 wall=gdiv(gmin(thickness.t,radius),radius);
    int thin=FX-toFX(wall);
    base=mulRGB(base,FX+weighted(kind==6?1170:kind==9?720:75,micro));
    rough+=fxMul(toFX(gread(mat.finish.w)),weighted(1400,micro)+weighted(380,spots-FX/2));
    if(ground){
        uint2 radial=gdiv(glength(xz(local)),gread(mat.upRadius.w));
        int heat=noiseAt(g3(gmul(radial,gi(19)),gmul(local.x,gi(8)),gmul(local.z,gi(8))),key+90);
        int hot=fxMul(toFX(ramp(630,940,radial)),fxK(230)+weighted(770,heat));
        int3 heatTint=blendRGB(tint(1040,790,610),tint(580,740,1080),fxSmooth(450,830,heat));
        base=mulRGB(mulRGB(base,blendRGB(FX,heatTint,weighted(720,hot))),FX+weighted(200,micro));
        rough+=weighted(95,micro)+weighted(32,heat-FX/2);
    }else if(kind==8&&f.recess!=0){
        base=mulRGB(base,fxK(200)+weighted(80,spots));
        rough=fxK(580)+weighted(120,spots);
    }
    if(f.recess!=0){
        int deposit=clamp(fxMul(patina,crevice+weighted(420,spots)),0,FX);
        base=blendRGB(base,fxK(24),weighted(520,deposit));
        rough+=weighted(140,deposit);
    }
    int wear=clamp(exposed+weighted(260,taps.scratch),0,FX);
    base=blendRGB(base,toFX3(gread3(mat.substrate)),wear);
    metal=blendCode(metal,toFX(gread(mat.substrate.w)),wear);
    rough=blendCode(rough,toFX(gread(mat.substrateRough)),wear);
    base=blendRGB(base,tint(70,140,120),clamp(fxMul(oxide,fxK(550)+weighted(450,thin)),0,FX));
    base=mulRGB(base,FX-weighted(640,dirt)-weighted(280,oil));
    metal=fxMul(metal,FX-clamp(dirt+oxide,0,FX));
    rough+=weighted(160,taps.scratch)+weighted(260,dirt)-weighted(280,oil)+weighted(280,oxide);
    base=blendRGB(base,toFX3(gread3(mat.markInk)),taps.tick);
    base=blendRGB(base,toFX3(gread3(mat.ink)),taps.decal);
    metal=blendCode(blendCode(metal,fxK(50),taps.tick),fxK(80),taps.decal);
    rough=blendCode(rough,fxK(490),max(taps.decal,taps.tick));
    int coat=FX;
    if(f.recess>=2){
        base=mulRGB(tint(31,36,43),FX+weighted(920,plies)+weighted(270,spots));metal=0;
        rough=fxK(690)-weighted(122,plies)+weighted(43,spots);
        coat=weighted(360,fxSmooth(40,690,ridge));
        rough-=weighted(290,coat);
    }
#ifdef ORGANIC
#ifdef LAMINATE
    if(kind>=17&&kind<=22){
        int4 value=tintLaminate(kind,micro,needle,spots,broad,int4(base,rough));
        base=value.xyz;rough=value.w;
#ifdef MIXED
        int fleck=noiseAt(gmul(local,gi(1450)),key+937)-FX/2;
        int variation=weighted(910,fleck)+weighted(570,spots-FX/2)+weighted(340,broad-FX/2);
        int3 factor=FX+mulRGB(tint(1180,1000,790),kind==17?weighted(280,variation):variation);
        base=mulRGB(base,max(fxK(120),factor));
        rough+=weighted(75,fleck);
#endif
    }else
#endif
#ifdef KNIT
    if(kind==15||kind==16){
        int hue=spots-FX/2;
        int detail=micro+weighted(460,hue)+weighted(210,broad-FX/2);
        base=mulRGB(base,FX+weighted(kind==15?220:860,detail)+mulRGB(tint(120,20,-90),hue));
        base=mulRGB(base,FX-weighted(220,threadMask));
        rough+=weighted(24,threadMask);
    }else
#endif
#ifdef TISSUE
    if(kind==24||kind==25){
        tissueFinish(kind,locationCode(local),locationCode(gsub(local,gread3(mat.centerHeight))).xy,
            spots,broad,thin,key,base,rough);
    }else
#endif
#ifdef FAUNA
    if(kind>=27){
        G3 diff=gsub(local,gread3(mat.centerHeight));
        if(negG(gread(mat.centerHeight.w))){
            uint2 d=glength(gdiv(diff,gread3(mat.rightDepth)));
            int mixCode=FX-toFX(ramp(670,1040,gadd(d,gain(90,gfromFX(micro)))));
            base=blendRGB(base,toFX3(gread3(mat.ink)),mixCode);
        }
        int2 radial=0;
        if(kind==30&&(any(diff.x)||any(diff.y)||any(diff.z)))radial=toFX3(normalized(diff)).xy;
        faunaFinish(kind,radial,micro,spots,broad,base,rough,ao);
    }else
#endif
    if(kind>=10||kind==2){
        organicFinish(kind,locationCode(local),locationCode(gsub(local,gread3(mat.centerHeight))).xy,
            micro,spots,broad,bend,thin,key,noiseAt(gmul(local,gi(31)),key+100)-FX/2,
            noiseAt(gmul(local,k3(220000,100000,260000)),key+11),base,rough);
    }
#endif
#ifdef GROOM
    if(all(gripValue==gi(-2))){
        int trans=toFX(gdot(bary,g3(gread(f.yarn[0].x),gread(f.yarn[1].x),gread(f.yarn[2].x))));
        ao=fxMul(ao,fxK(90)+weighted(910,trans));
        base=mulRGB(base,fxK(140)+weighted(860,trans));
    }
#endif
    G3 emission=gread3(mat.emissionRough);
#ifdef FAUNA
    if(kind==2||kind==6||kind==9){
        int grit=clamp(fxK(480)-weighted(800,micro)+weighted(650,spots-FX/2)+weighted(450,broad-FX/2),0,FX);
        base=mulRGB(base,FX+mulRGB(tint(410,630,890),FX/2-grit));
        rough+=weighted(130,grit);
        ao=fxMul(ao,FX-weighted(190,grit));
    }
    if(kind==29){
        G3 position=gmul(local,gi(59));
        int3 pulse=int3(noiseAt(gain(270,position),key),noiseAt(position,key+7),noiseAt(gmul(position,gi(3)),key+11));
        emission=gmul(emission,gfromFX(pulseMask(pulse,phaseG(gain(330,position.y)),thin,bend)));
    }
#endif
    AtlasSample result=(AtlasSample)0;
    result.base=g4(fromFX3(base),gfromFX(taps.decal));
    result.flow=flowDirection(id,local,T,B);
    result.normal=g4(tn,coverage);
    result.orm=g4(fromFX3(int3(ao,clamp(rough,0,FX),clamp(metal,0,FX))),gfromFX(taps.tick));
    result.emission=g4(emission,gread(mat.coat.y));
    result.geometry=g4(g3(gfromFX((FX+bend+1)>>1),wall,gradient),gmul(gfromFX(coat),gread(mat.coat.x)));
    return result;
}
