// Graph nodes receive metric positions in mm and dimensionless UVs.
// Q31.32 arithmetic, except for the Q4.27 noise and trigonometric kernels.
G3 graphRotate(G3 p,G3 center,uint2 angle){
    uint2 turns=gdiv(angle,uint2(1216271633u,6u));
    uint2 s=gfromFX(fxSin(phaseG(turns))),c=gfromFX(fxCos(phaseG(turns)));
    G3 d=gsub(p,center);
    return gadd(center,g3(gsub(gmul(c,d.x),gmul(s,d.y)),gadd(gmul(s,d.x),gmul(c,d.y)),p.z));
}
int nearCell(uint2 x,uint count){
    int index=int(gadd(x,GHALF).y);
    return count==0u?index:clamp(index,0,int(count)-1);
}
G4 graphRepeat(G3 p,G3 pitch,G3 count,uint2 stagger,bool volume,uint key){
    G3 origin=gmul(gmax(gsub(count,GONE),GZERO),GHALF);
    G3 q=gadd(gdiv(p,pitch),origin);
    int y=nearCell(q.y,count.y.y);
    if(y&1)q.x=gsub(q.x,stagger);
    int x=nearCell(q.x,count.x.y),z=volume?nearCell(q.z,count.z.y):0;
    G3 cell=g3(gi(x),gi(y),gi(z));
    return g4(gmul(gsub(q,cell),pitch),brandG(graphKey(int3(x,y,z),key)));
}
uint2 graphFbm(G3 p,uint octaves,uint2 lacunarity,uint2 gain,bool ridge,uint key){
    FractalSum s;
    s.sum=s.total=0;s.weight=s.feedback=FX;
    [loop]for(uint i=0;i<octaves;i++){
        s=octave(s,noiseCode(gridG(p),phaseG(p),key+i),toFX(gain),ridge);
        if(i+1<octaves)p=gmul(p,lacunarity);
    }
    return gfromFX(unitRatio(s.sum,s.total));
}
uint2 graphStreak(G3 p,G3 axis,uint2 stretch,uint key){
    uint2 k=gmul(gdot(axis,p),gsub(GONE,gdiv(GONE,stretch)));
    return graphFbm(gsub(p,gmul(axis,k)),3,gi(2),GHALF,false,key);
}
G3 graphVoronoi(G3 p,bool volume,uint2 jitter,uint key){
    int3 r=cellRadii(gridG(p),phaseG(p),volume,toFX(jitter),key);
    return g3(gfromFX(r.x),gfromFX(r.y),gfromFX(r.z));
}
uint2 graphSegment(G3 p,G3 a,G3 b){
    G3 e=gsub(b,a),d=gsub(p,a);
    uint2 side=gdot(d,e),norm=gdot(e,e);
    uint2 t=gdiv(gmax(GZERO,gmin(side,norm)),norm);
    return glength(gsub(d,gmul(e,t)));
}
uint2 graphRound(G3 p,G3 dims,uint2 radius){
    G3 q=gadd(gsub(gabs(p),gmul(dims,GHALF)),radius);
    return gsub(gadd(glength(gxy(gmax(q,GZERO))),gmin(GZERO,gmax(q.x,q.y))),radius);
}
uint2 graphChamfer(G3 p,G3 dims,uint2 cut){
    G3 q=gsub(gabs(p),gmul(dims,GHALF));
    uint2 t=gmax(q.x,q.y);
    if(lessG(gneg(cut),gmin(q.x,q.y))){
        uint2 v=graphSegment(q,g2(gneg(cut),GZERO),g2(GZERO,gneg(cut)));
        t=negG(gadd(gadd(q.x,q.y),cut))?gneg(v):v;
    }
    return t;
}
uint2 graphChevron(G3 p,G3 dims,uint2 stroke){
    G3 d=gmul(dims,GHALF);
    return gsub(graphSegment(g2(gabs(p.x),p.y),g2(GZERO,d.y),g2(d.x,gneg(d.y))),gmul(stroke,GHALF));
}
G3 graphPanel(G3 p,G3 dims,uint2 groove,uint2 chamfer,uint2 miter,uint2 notch,uint subdiv,uint seedKey){
    int2 cell=int2(nearCell(gdiv(p.x,dims.x),0),nearCell(gdiv(p.y,dims.y),0));
    uint key=graphKey(int3(cell,0),seedKey);
    p=gsub(p,gmul(g2(gi(cell.x),gi(cell.y)),dims));
    [loop]for(uint i=0;i<subdiv;i++){
        bool horizontal=!lessG(dims.x,dims.y);
        uint2 width=horizontal?dims.x:dims.y;
        uint2 cut=gmul(gsub(brandG(key),GHALF),gmul(width,uint2(858993459u,0)));
        bool high=!lessG(horizontal?p.x:p.y,cut);
        uint2 mid=gmul(width,GHALF);
        uint2 off=gmul(gadd(cut,high?mid:gneg(mid)),GHALF);
        uint2 lengthLeft=high?gsub(mid,cut):gadd(mid,cut);
        if(horizontal){p.x=gsub(p.x,off);dims.x=lengthLeft;}
        else{p.y=gsub(p.y,off);dims.y=lengthLeft;}
        key=hash(key+(high?1u:2u));
    }
    G3 inside=gsub(gmul(dims,GHALF),gabs(p));
    uint2 edge=gmin(inside.x,inside.y);
    uint2 diag=uint2(3037000500u,0);
    if(any(miter))edge=gmin(edge,gmul(gsub(gadd(inside.x,inside.y),miter),diag));
    if(any(notch))edge=gmin(edge,gmul(gsub(gadd(inside.y,gabs(p.x)),notch),diag));
    edge=gsub(edge,gmul(groove,GHALF));
    return g3(edge,gdiv(gmin(chamfer,gmax(edge,GZERO)),chamfer),brandG(key+3));
}
uint2 centerPhase(uint2 v){return gsub(uint2(v.x,0),GHALF);}
G3 graphHex(G3 p,uint2 pitch,uint2 wall,uint key){
    uint2 height=gmul(pitch,uint2(3144134277u,1u));
    G3 period=g2(pitch,height);
    uint2 x=gdiv(p.x,pitch),y=gdiv(p.y,height);
    G3 a=gmul(g2(centerPhase(gadd(x,GHALF)),centerPhase(gadd(y,GHALF))),period);
    G3 b=gmul(g2(centerPhase(x),centerPhase(y)),period);
    G3 q=a;
    if(lessG(gdot(b,b),gdot(a,a)))q=b;
    G3 d=gmul(gsub(p,q),gi(2));
    int2 cell=int2(nearCell(gdiv(d.x,pitch),0),nearCell(gdiv(d.y,height),0));
    uint2 support=gmax(gabs(q.x),gdot(gabs(q),g2(GHALF,uint2(3719550787u,0u))));
    uint2 edge=gsub(gmul(gsub(pitch,wall),GHALF),support);
    return g3(glength(q),edge,brandG(graphKey(int3(cell,0),key)));
}
uint2 graphStencil(G3 p,uint start,uint count,uint2 height,uint2 stroke,uint2 spacing){
    uint2 unit=gdiv(height,gi(12)),advance=gadd(gmul(gi(10),unit),spacing);
    uint2 x=gadd(p.x,gmul(gmul(gi(int(count)-1),GHALF),advance));
    uint2 d=stroke;
    if(!lessG(gmul(gadd(height,stroke),GHALF),gabs(p.y))){
        uint2 span=gadd(gmul(gi(4),unit),gmul(stroke,GHALF));
        int lo=max(0,-int(gdiv(gsub(span,x),advance).y));
        int hi=min(int(count)-1,int(gdiv(gadd(x,span),advance).y));
        [loop]for(int i=lo;i<=hi;i++){
            G3 q=gadd(gdiv(g2(gsub(x,gmul(gi(i),advance)),gneg(p.y)),unit),g2(gi(5),gi(7)));
            [loop]for(uint j=0;j<12;j++){
                Wide4 ab=graphData[start+12*i+j];
                if(!any(ab.x.whole)&&!any(ab.x.fracWords))break;
                G3 a=g2(gread(ab.x),gread(ab.y)),b=g2(gread(ab.z),gread(ab.w));
                d=gmin(d,gmul(unit,graphSegment(q,a,b)));
            }
        }
    }
    return gsub(GONE,gsmooth(gmul(uint2(1717986918u,0u),stroke),gmul(uint2(2576980378u,0u),stroke),d));
}
G3 graphPlane(G3 p,G3 u,G3 v){return g3(gdot(p,u),gdot(p,v),gdot(p,gcross(u,v)));}
uint2 graphTile(G3 p,G3 pitch,uint2 stagger,uint2 joint){
    uint2 x=gdiv(p.x,pitch.x),y=gdiv(p.y,pitch.y);
    if(y.y&1u)x=gadd(x,stagger);
    uint2 a=gmul(gsub(GHALF,gabs(centerPhase(x))),pitch.x);
    uint2 b=gmul(gsub(GHALF,gabs(centerPhase(y))),pitch.y);
    return gsmooth(gmul(uint2(1288490189u,0u),joint),gmul(uint2(3006477107u,0u),joint),gmin(a,b));
}
uint2 graphStroke(G3 p,uint start,uint count,uint2 radius,uint2 hardness){
    G3 a=gread3(graphData[start]);
    uint2 d=glength(gsub(p,a));
    [loop]for(uint i=1;i<count;++i){
        G3 b=gread3(graphData[start+i]);
        d=gmin(d,graphSegment(p,a,b));a=b;
    }
    return gsub(GONE,gsmooth(hardness,GONE,gdiv(gmin(d,radius),radius)));
}

// Premultiplied samples have 56 fractional bits. Narrow only after the
// last bilinear blend, carrying the low-word rounding into the high word.
uint2 graphChannel(uint lo,uint hi){
    return addWide(uint2((lo>>24)|(hi<<8),hi>>24),uint2((lo>>23)&1u,0));
}
G4 graphBilinear(uint3 img,G3 uv){
#ifdef LINEAR_MASTER
    uint2 coord=uint2(uv.x.x,uv.y.x);
    uint2 sub=coord*img.yz;
    uint2 at=highProduct(uint4(coord,0,0),uint4(img.yz,0,0)).xy+img.yz-uint2(sub<0x80000000u);
    uint2 w=sub-0x80000000u;
    G4 row[2];
    [unroll] for(uint j=0;j<2;j++){
        uint start=img.x+((at.y+j)%img.z)*img.y;
        Wide4 a=graphData[start+at.x%img.y],b=graphData[start+(at.x+1u)%img.y];
        row[j]=g4(gmix(gread3(a),gread3(b),uint2(w.x,0)),gmix(gread(a.w),gread(b.w),uint2(w.x,0)));
    }
    return g4(gmix(row[0].xyz,row[1].xyz,uint2(w.y,0)),gmix(row[0].w,row[1].w,uint2(w.y,0)));
#else
    ImageCode x=graphBilinearCode(img,uint2(uv.x.x,uv.y.x));
    return g4(g3(graphChannel(x.lo.x,x.hi.x),graphChannel(x.lo.y,x.hi.y),
              graphChannel(x.lo.z,x.hi.z)),graphChannel(x.lo.w,x.hi.w));
#endif
}
G4 graphFilter(uint3 img,G3 uv,uint2 blur){
    G4 outPixel=(G4)0;
    if(!any(blur))outPixel=graphBilinear(img,uv);
    else{
        uint2 dx=gdiv(blur,gi(int(img.y))),dy=gdiv(blur,gi(int(img.z)));
        [loop]for(uint i=0;i<4u;i++){
            G3 shift=g2((i&1u)?dx:gneg(dx),(i&2u)?dy:gneg(dy));
            outPixel=gadd4(outPixel,graphBilinear(img,gadd(uv,shift)));
        }
        outPixel=gscale4(outPixel,uint2(1073741824u,0));
    }
    return outPixel;
}
G3 graphSample(uint3 img,G3 p,G3 n,bool tri,uint2 blur){
    G4 c=graphFilter(img,p,blur);
    if(tri){
        G3 w=gmul(n,n);w=gmul(w,w);
        G4 a=graphFilter(img,g2(p.z,p.y),blur),b=graphFilter(img,g2(p.x,p.z),blur);
        // The common normalization of RGB and alpha cancels in their ratio.
        c=gadd4(gadd4(gscale4(a,w.x),gscale4(b,w.y)),gscale4(c,w.z));
    }
    G3 result=(G3)0;
    if(any(c.w))result=gdiv(c.xyz,c.w);
    return result;
}
G3 graphComposite(G3 base,G4 photos){
    return gmix(base,gdiv(photos.xyz,gmax(photos.w,uint2(4295u,0))),gunit(photos.w));
}

// A window is one 128-byte row of signed Q31.32 pairs. Face heads
// share a row, indexed by original coverage address.
G3 windowVector(Wide a){return g3(a.fracWords.xy,a.fracWords.zw,a.whole.xy);}
uint2 graphSurfaceStroke(G3 local,uint part,uint face,uint owner,uint first,uint table,
                         G3 x,G3 y,G3 z,uint2 radius,uint2 hardness){
    if(part!=owner)return GZERO;
    uint f=face-first;
    Wide4 heads=graphData[table+f/32];
    uint4 slots[8]={heads.x.fracWords,heads.x.whole,heads.y.fracWords,heads.y.whole,
                    heads.z.fracWords,heads.z.whole,heads.w.fracWords,heads.w.whole};
    uint at=slots[(f/4)%8][f%4];
    if(at==0)return GZERO;
    G3 p=gadd(gadd(gmul(x,local.x),gmul(y,local.y)),gmul(z,local.z));
    uint2 outer=gdiv(gmul(radius,gi(2)),gadd(GONE,hardness)),d=outer;
    uint2 epsilon=uint2(4295u,0);
    [loop]while(at!=0){
        Wide4 row=graphData[at];
        at=row.x.whole.z;
        G3 origin=windowVector(row.x);
        uint kind=row.x.whole.w;
        if(kind==0){
            d=gmin(d,graphSegment(p,origin,windowVector(row.y)));
            continue;
        }
        if(lessG(gadd(gdot(windowVector(row.z),p),epsilon),row.z.whole.zw)||
           lessG(gadd(gdot(windowVector(row.w),p),epsilon),row.w.whole.zw))continue;
        G3 delta=gsub(p,origin);
        if(kind==1u){
            d=gmin(d,gadd(glength(delta),row.y.whole.zw));
        }else{
            uint2 h=gdot(delta,windowVector(row.y));
            if(!lessG(h,gneg(epsilon)))d=gmin(d,gmax(h,GZERO));
        }
    }
    return gsub(GONE,gsmooth(hardness,GONE,gdiv(d,outer)));
}
