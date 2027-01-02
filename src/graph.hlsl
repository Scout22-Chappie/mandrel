// Boundary to the bake evaluator. Graph attributes, layers, relief and
// projected image coordinates use Q31.32 including negative positions.
StructuredBuffer<uint> graphSlots:register(t14);
struct GraphInput {G3 p,n,orm,geom,uv,world,normal;uint part,face;};
struct GraphSurface {G3 base,tn,emission,orm;uint2 height,alpha,strength,angle;G3 coat;};
struct GraphStep {G3 T,B,dt,db,mm,localT,localB;};
struct Relief {G3 slope;uint2 curvature,ao;};
GraphSurface graphEval(uint slot,GraphInput g,GraphSurface r,GraphStep d);
uint2 graphHeight(uint slot,GraphInput g);
// Project each registered image independently. Use the full assembly
// visibility query, including other opaque parts.
G4 graphPhoto(GraphInput g,uint3 img,G3 origin,G3 right,G3 down,G3 back,
              G3 principal,uint2 focal,bool perspective,G3 gain,uint2 weight){
    G3 delta=gsub(gmul(g.world,gi(1000)),origin);
    uint2 z=perspective?gneg(gdot(delta,back)):GONE;
    G4 result=(G4)0;
    if(lessG(GZERO,z)){
        G3 proj=g2(gdot(delta,right),gdot(delta,down));
        G3 pixel=gadd(principal,gmul(gdiv(proj,z),focal));
        G3 dims=g2(gi(int(img.y)),gi(int(img.z)));
        G3 border=gmin(pixel,gsub(dims,pixel));
        uint2 margin=gmin(border.x,border.y);
        if(!lessG(margin,GHALF)){
            G3 dir=back;
            uint2 len=gread(raw_maxDistance);
            if(perspective){
                uint2 dist=glength(delta);
                dir=gdiv(gneg(delta),dist);len=gdiv(dist,gi(1000));
            }
            uint2 facing=gunit(gdot(g.normal,dir));
            if(lessG(uint2(343597384u,0),facing)){
                G3 start=gadd(g.world,gmul(dir,gmul(gread(raw_epsilon),gi(3))));
                if(photoVisible(start,dir,len,g.part,g.face)){
                    G4 c=graphBilinear(img,g2(gdiv(pixel.x,dims.x),gdiv(pixel.y,dims.y)));
                    if(any(c.w)){
                        G3 col=gdiv(c.xyz,c.w);
                        uint2 luma=gluma(col);
                        uint2 a=gmul(gmul(c.w,weight),gmul(facing,facing));
                        a=gmul(a,gsmooth(GHALF,gi(6),margin));
                        a=gmul(a,gsmooth(uint2(42949673u,0),uint2(257698038u,0),luma));
                        a=gmul(a,gsub(GONE,gsmooth(uint2(3092376453u,0),uint2(4123168604u,0),luma)));
                        result=g4(gmul(gmul(col,gain),a),a);
                    }
                }
            }
        }
    }
    return result;
}
Relief graphRelief(uint slot,GraphInput g,GraphStep d,uint2 center){
    uint2 h[4];
    [loop]for(uint i=0;i<4u;++i){
        G3 w=d.T,local=d.localT,uv=d.dt;
        if(i>=2u){w=d.B;local=d.localB;uv=d.db;}
        if(i&1u){w=gneg(w);local=gneg(local);uv=gneg(uv);}
        GraphInput at=g;
        at.world=gadd(at.world,w);at.p=gadd(at.p,local);at.uv=gadd(at.uv,uv);
        h[i]=gsub(graphHeight(slot,at),center);
    }
    Relief outRelief;
    outRelief.slope=g2(gdiv(gsub(h[0],h[1]),shiftWide(d.mm.x)),gdiv(gsub(h[2],h[3]),shiftWide(d.mm.y)));
    uint2 a=gdiv(gadd(h[0],h[1]),d.mm.x),b=gdiv(gadd(h[2],h[3]),d.mm.y);
    outRelief.curvature=gmin(GONE,gmax(gneg(GONE),gmul(gneg(GHALF),gadd(a,b))));
    outRelief.ao=gdiv(GONE,gadd(GONE,gadd(gmax(a,GZERO),gmax(b,GZERO))));
    return outRelief;
}
// Metric texture gradients are precomputed per triangle in Q127.128.
// Project them onto the actual tangent frame to sample one full output
// texel across the two sides, including anisotropically stretched islands.
G3 atCorner(G3 a,G3 b,G3 c,G3 weights){
    return gadd(gadd(gmul(a,weights.x),gmul(b,weights.y)),gmul(c,weights.z));
}
uint2 baryWord(uint w){return uint2(w<<1,w>>31);}
AtlasSample graphSampleSurface(uint addr,uint2 pixel,uint2 uv){
    AtlasSample t=atlasBase(addr,pixel,uv);
    PackedFace f=faces[addr-1];
    uint id=f.part,slot=graphSlots[id];
#ifdef PREMULTIPLY
    if(slot==0xffffffffu)t.base.w=GONE;
#endif
    uint2 angle=gread(programs[id].flow.z);
    [branch]if(slot!=0xffffffffu){
        uint3 b=footprintWeights(cornerUV(f,0),cornerUV(f,1),cornerUV(f,2),int2(uv));
        G3 w=g3(baryWord(b.x),baryWord(b.y),baryWord(b.z));
        G3 p=atCorner(gread3(f.posU[0]),gread3(f.posU[1]),gread3(f.posU[2]),w);
        G3 n=graphNormal(atCorner(gread3(f.normalV[0]),gread3(f.normalV[1]),gread3(f.normalV[2]),w));
        G3 tang=atCorner(gread3(f.tangent[0]),gread3(f.tangent[1]),gread3(f.tangent[2]),w);
        uint2 hand=gdot(g3(gread(f.tangent[0].w),gread(f.tangent[1].w),gread(f.tangent[2].w)),w);
        G3 T=graphNormal(gsub(tang,gmul(n,gdot(n,tang)))),B=gcross(n,T);
        if(negG(hand))B=gneg(B);
        Matrix m=worldToLocal[id];
        GraphInput g=(GraphInput)0;
        G3 localT=graphDirection(m,T),localB=graphDirection(m,B);
        g.p=gmul(gadd(graphDirection(m,p),gread3(m.col[3])),gi(1000));
        g.n=graphNormal(gcross(localT,localB));
        if(negG(hand)!=negG(gread(programs[id].parity)))g.n=gneg(g.n);
        g.world=p;g.normal=n;g.part=id;g.face=addr-1;
        g.geom=t.geometry.xyz;g.orm=t.orm.xyz;
        g.uv=g2(uint2(uv.x<<2,uv.x>>30),uint2(uv.y<<2,uv.y>>30));
        GraphSurface r=(GraphSurface)0;
        r.base=t.base.xyz;r.tn=t.normal.xyz;
        r.emission=t.emission.xyz;r.orm=g.orm;r.alpha=t.base.w;
        r.coat=g2(t.geometry.w,t.emission.w);
        r.strength=t.flow.z;r.angle=angle;
        G3 gu=readPoint(f.gradU),gv=readPoint(f.gradV);
        G3 dt=g2(gdot(T,gu),gdot(T,gv)),db=g2(gdot(B,gu),gdot(B,gv));
        uint2 halfTexel=gdiv(GHALF,gi(int(size)));
        uint2 stepT=gdiv(halfTexel,glength(dt)),stepB=gdiv(halfTexel,glength(db));
        GraphStep d;
        d.mm=gmul(g2(stepT,stepB),gi(1000));
        d.T=gmul(T,stepT);d.B=gmul(B,stepB);
        d.localT=gmul(localT,d.mm.x);d.localB=gmul(localB,d.mm.y);
        d.dt=gmul(dt,stepT);d.db=gmul(db,stepB);
        GraphSurface q=graphEval(slot,g,r,d);
        if(any(q.strength!=gunit(q.strength))||!lessG(GZERO,q.tn.z))t.normal.w=GHALF;
        if(any(q.coat.x!=gunit(q.coat.x))||any(q.coat.y!=gunit(q.coat.y)))t.normal.w=uint2(536870912u,0);
        t.geometry.w=q.coat.x;t.emission.w=q.coat.y;
        t.flow.z=q.strength;angle=q.angle;
#ifdef LINEAR_MASTER
        t.height=q.height;
        if(any(q.alpha!=gunit(q.alpha))||any(q.orm.x!=gunit(q.orm.x))||any(q.orm.y!=gunit(q.orm.y))||any(q.orm.z!=gunit(q.orm.z)))graphInvalid=true;
        t.base=g4(q.base,q.alpha);
        t.emission.xyz=q.emission;
#else
        t.base=g4(graphUnit(q.base),gunit(q.alpha));
        t.emission.xyz=graphUnit(q.emission);
#endif
        t.normal.xyz=graphNormal(q.tn);
        t.orm.xyz=graphUnit(q.orm);
    }
    t.flow=turnFlow(t.flow,angle);
    return t;
}
