cbuffer Camera : register(b0) {
    Matrix raw_viewProjection;
    Wide3 raw_cameraVector,raw_cameraUp,raw_eye,raw_tintRGB;
    Wide raw_nearClip;
    Wide4 raw_lights[32];
    Wide3 raw_spotCenter; Wide raw_innerCos;
    Wide3 raw_spotAxis; Wide raw_outerCos;
    Wide3 raw_spotIntensity; Wide raw_sourceRadius2;
    Wide4 raw_viewport;
    uint passIndex,flags,lightCount,reservedCode;
};

struct Vertex {
    Wide3 edgeTint,transmission,position,diffusion,normal;
    Wide4 baseMetal;
    Wide roughness;
    uint id;
    Wide2 uv;
    Wide4 tangent,emissionOpacity,layer;
};
StructuredBuffer<Vertex> vertices : register(t10);
struct Surface {
    int3 normal,tangent,diffusion,edgeTint,base,emission,dist;
    int metal,rough,opacity,hand;
    uint id;
    uint2 pixel;
    uint2 clipW,depth;
    G3 position,transmission,layer,uv;
};
static int3 toEye,axisT,edgeTint;
static int strength;
static G3 uvDx,uvDy;
static uint texLod;
static uint2 texPos;
static uint2 texSize;
Texture2D<uint4> baseMap : register(t1);
Texture2D<uint4> tangentMap : register(t2);
Texture2D<uint4> ormMap : register(t3);
Texture2D<uint4> emissionMap : register(t4);
Texture2D<uint4> geometryMap : register(t5);
// Input values are unsigned linear codes. Bilinear and trilinear weights
// have 16 fractional bits. Retain the fractional channel until lighting.
uint4 blendCode(uint4 a,uint4 b,uint f){
    uint4 d=max(a,b)-min(a,b);
    uint4 v=(d>>16)*f+(((d&65535u)*f+32768u)>>16);
    return b>=a?a+v:a-v;
}
uint4 filterCode(Texture2D<uint4> tex,uint2 coord,uint2 dims,uint level){
    uint2 pos=max(coord,32768u)-32768u;
    uint2 p=min(pos>>16,dims-1u),q=min(p+1u,dims-1u);
    uint2 t=pos&65535u;
    uint4 a=tex.Load(int3(p,level)),b=tex.Load(int3(q.x,p.y,level));
    uint4 c=tex.Load(int3(p.x,q.y,level)),d=tex.Load(int3(q,level));
    return blendCode((a<<16)+(b-a)*t.x,(c<<16)+(d-c)*t.x,t.y);
}
Texture2D<uint4> behind : register(t9);
Texture2D<uint4> flowMap : register(t8);
Texture2D<uint4> positionLow:register(t7);
Texture2D<uint4> positionHigh:register(t11);
Texture2D<uint> lightDistance:register(t6);
#ifdef LINEAR_MAPS
G4 mixLinear(G4 a,G4 b,uint w){
    uint2 t=uint2(w<<16,0);
    return g4(gmix(a.xyz,b.xyz,t),gmix(a.w,b.w,t));
}
G4 readLinear(Texture2D<uint4> tex,uint2 coord,uint2 dims,uint level){
    uint2 pos=max(coord,32768u)-32768u;
    uint2 p=min(pos>>16,dims-1u),q=min(p+1u,dims-1u);
    uint2 t=pos&65535u;
    G4 a=fixedPixel(tex.Load(int3(p,level))),b=fixedPixel(tex.Load(int3(q.x,p.y,level)));
    G4 c=fixedPixel(tex.Load(int3(p.x,q.y,level))),d=fixedPixel(tex.Load(int3(q,level)));
    return mixLinear(mixLinear(a,b,t.x),mixLinear(c,d,t.x),t.y);
}
G4 linearAt(Texture2D<uint4> tex){
    uint level=texLod>>16;
    G4 v=readLinear(tex,texPos,texSize,level);
    if((texLod&65535u)!=0u)v=mixLinear(v,readLinear(tex,texPos>>1,texSize>>1,level+1u),texLod&65535u);
    return v;
}
int4 materialAt(Texture2D<uint4> tex){
    G4 v=linearAt(tex);
    return int4(toFX(v.xyz.x),toFX(v.xyz.y),toFX(v.xyz.z),toFX(v.w));
}
#else
int4 materialAt(Texture2D<uint4> tex){
    uint level=texLod>>16;
    uint4 v=filterCode(tex,texPos,texSize,level);
    if((texLod&65535u)!=0u)v=blendCode(v,filterCode(tex,texPos>>1,texSize>>1,level+1u),texLod&65535u);
    return int4((v/65535u)*2048u+((v%65535u)*2048u+32767u)/65535u);
}
#endif
uint coord16(uint2 x){return (x.y<<16)+(x.x>>16)+((x.x>>15)&1u);}
void textureAddress(G3 uv){
    uint w=reservedCode&65535u;
    uint levels=reservedCode>>16;
    uint2 scale=gi(int(w));
    uint2 rho=gmul(gmax(glength(uvDx),glength(uvDy)),scale);
    texLod=mipLevel(rho,levels);
    texSize=w>>(texLod>>16);
    texPos=uint2(coord16(gmul(gunit(uv.x),scale)),coord16(gmul(gunit(uv.y),scale)))>>(texLod>>16);
}
uint2 skyComponent(uint x){return uint2(x<<8,x>>24);}
G3 panorama(int3 dir,uint level){
    uint3 v=panoramaCode(clamp(dir,-FX,FX)*8,level);
    return g3(skyComponent(v.x),skyComponent(v.y),skyComponent(v.z));
}
int4 integral(int nv,int rough){
    return int4(integralCode(fxTo30(nv),fxTo30(rough))<<3);
}
uint2 widths(int rough){return widthCode(fxTo30(rough),fxTo30(strength));}
int effectiveRough(int rough){return from30(effectiveCode(widths(rough)));}
uint3 opticalCode(int3 v){return uint3(clamp(v,0,FX))<<3;}
int3 f82(int3 f0,int metal){
    return int3(correctionCode(opticalCode(f0),fxTo30(metal),opticalCode(edgeTint))<<1);
}
G3 compensate(G3 energy,int3 f0,int escape){
    // The LUT floor is one ten-thousandth.
    uint2 factor=gsub(gdiv(GONE,gfromFX(max(13422,escape))),GONE);
    return gmul(energy,gadd(GONE,gmul(wideFX(f0),factor)));
}
int3 fixedDirection(){return normalFX(triplet(-460,840,620));}
int3 keyColor(){return triplet(1650,1520,1380);}
G3 cookTorranceDir(int3 n,int3 base,int metal,int rough,int3 f0,int nv,int3 L,G3 radiance){
    int3 H=normalFX(L+toEye);
    int nl=clamp(innerFX(n,L),0,FX),vh=clamp(innerFX(toEye,H),0,FX);
    uint2 a=widths(rough);
    int3 T=axisT,B=crossFX(n,T);
    uint3 h=opticalCode(abs(int3(innerFX(T,H),innerFX(B,H),innerFX(n,H))));
    uint3 v=opticalCode(abs(int3(innerFX(T,toEye),innerFX(B,toEye),nv)));
    uint3 l=opticalCode(abs(int3(innerFX(T,L),innerFX(B,L),nl)));
    uint3 F=fresnelCode(opticalCode(f0),fxTo30(metal),opticalCode(edgeTint),fxTo30(vh));
    // Multiply by the cosine first. At grazing angles visibility by
    // itself can be very large even when the incident flux vanishes.
    uint2 mask=mulWide(visibilityCode(v,l,a),gfromFX(nl));
    uint2 spec=gmul(distributionCode(h,a),mask);
    G3 reflected=gmul(g3(q30ToWide(F.x),q30ToWide(F.y),q30ToWide(F.z)),spec);
    int escape=integral(nv,from30(effectiveCode(a))).z;
    uint3 d=diffuseCode(opticalCode(base),F,fxTo30(metal));
    G3 diffuse=scaleFX(g3(q30ToWide(d.x),q30ToWide(d.y),q30ToWide(d.z)),nl);
    return gmul(gadd(diffuse,compensate(reflected,f0,escape)),radiance);
}
G3 keyLight(int3 n,int3 base,int metal,int rough,int3 f0,int nv){
    return cookTorranceDir(n,base,metal,rough,f0,nv,fixedDirection(),wideFX(keyColor()));
}
uint2 projectionW(G3 p){
    G3 row=g3(gread(raw_viewProjection.col[0].w),gread(raw_viewProjection.col[1].w),gread(raw_viewProjection.col[2].w));
    return gadd(gdot(row,p),gread(raw_viewProjection.col[3].w));
}
#ifdef DOWNLIGHTS
int contactOcclusion(Surface s,int3 normal){
    G3 row=g3(gread(raw_viewProjection.col[0].y),gread(raw_viewProjection.col[1].y),gread(raw_viewProjection.col[2].y));
    uint2 span=gmul(glength(row),gread(raw_viewport.w));
    uint2 reach=gmin(gi(90),gmax(gi(4),gdiv(gmul(span,metric(160)),s.clipW)));
    uint2 lo=uint2(raw_viewport.x.whole.x,raw_viewport.y.whole.x);
    uint2 end=lo+uint2(raw_viewport.z.whole.x,raw_viewport.w.whole.x);
    int2 ray=int2(128553740,38567464);
    uint sum=0;
    [loop]for(uint i=0u;i<24u;i++){
        int u=int(((2u*i+1u)*2796203u));
        uint2 r=gadd(metric(1400),gmul(reach,gfromFX(fxMul(u,u))));
        uint2 px=gadd(gi(int(s.pixel.x)),gmul(r,gfromFX(ray.x)));
        uint2 py=gadd(gi(int(s.pixel.y)),gmul(r,gfromFX(ray.y)));
        ray=int2(-fxMul(98967992,ray.x)-fxMul(90662733,ray.y),fxMul(90662733,ray.x)-fxMul(98967992,ray.y));
        uint2 pos=uint2(px.y,py.y);
        if(any(pos<lo)||any(pos>=end))continue;
        uint4 low=positionLow.Load(int3(pos,0));
        if(!low.w)continue;
        uint3 high=positionHigh.Load(int3(pos,0)).xyz;
        G3 world=g3(uint2(low.x,high.x),uint2(low.y,high.y),uint2(low.z,high.z));
        G3 delta=gsub(world,s.position);
        uint2 d=glength(delta);
        if(!lessG(d,metric(430)))continue;
        uint2 proj=gsub(gdot(wideFX(normal),delta),metric(1));
        int v=toFX(gdiv(proj,gmax(d,metric(1))))-fxK(40);
        sum+=uint(fxMul(clamp(v,0,FX),FX-fractionRamp(50,430,toFX(d))));
    }
    // 5.6/24 times the sum, converted from Q27 to Q25.
    return decayFX((sum/120u)*7u+((sum%120u)*7u+60u)/120u);
}
int beamVisibility(uint j,G3 delta,int nl){
    uint2 y=delta.y;
    int visibility=0;
    if(lessG(metric(35),y)&&lessG(y,gi(12))&&nl>0){
        G3 q=gdiv(gneg(g2(delta.x,delta.z)),gmul(gi(5),y));
        uint2 radial=glength(q);
        if(lessG(radial,metric(490))){
            uint w,h;lightDistance.GetDimensions(w,h);
            uint size=w/6u;
            G3 loc=gmul(gadd(q,GHALF),gi(int(size)));
            int2 pixel=int2(uint2(loc.x.y,loc.y.y)+uint2(j%6u,j/6u)*size);
            int bias=min(fxK(70),unitRatio(fxK(11),max(fxK(120),nl)));
            uint2 depth=gsub(gmul(y,gfromFX(FX-bias)),metric(3));
            uint z=(depth.y<<28)+(depth.x>>4)+((depth.x>>3)&1u);
            uint clear=0;
            [unroll]for(int ay=-1;ay<=1;ay++)[unroll]for(int ax=-1;ax<=1;ax++)
                clear+=uint(z<=lightDistance.Load(int3(pixel+int2(ax,ay),0)));
            visibility=int((uint(FX-fractionRamp(270,490,toFX(radial)))*clear+4u)/9u);
        }
    }
    return visibility;
}
#endif
int3 environmentOnce(int3 f0,int metal,int4 lut){
    return max(0,productFX(f0,lut.x)+lut.y-productFX(f82(f0,metal),lut.w));
}
G3 illuminate(int3 n,int3 base,int3 orm,G3 emission,G3 P){
    int nv=clamp(innerFX(n,toEye),0,FX);
    int3 f0=mixFX(fxK(40),base,orm.z);
    G3 direct=(G3)0;
#ifdef FIXTURES
    uint count=lightCount;
#ifdef DOWNLIGHTS
    count++;
#endif
    [loop]for(uint j=0;j<count;j++){
        G3 energy;
        int3 dir;
#ifdef DOWNLIGHTS
        if(j==lightCount){
            dir=normalFX(triplet(-320,540,1000));energy=wideFX(triplet(1170,1040,910));
        }else
#endif
        {
        G3 delta=gsub(gread3(raw_lights[j]),P);
        uint2 len=gread(raw_lights[j].w);
        uint2 divisor=gadd(gdot(delta,delta),gmul(metric(84),gmul(len,len)));
        energy=gmul(positionCode(raw_tintRGB),gdiv(gmul(metric(760),len),divisor));
        dir=directionFX(delta,uint2(135819u,0));
#ifdef DOWNLIGHTS
        int vis=beamVisibility(j,delta,innerFX(n,dir));
        if(vis<=0)continue;
        energy=scaleFX(energy,weighted(5800,vis));
#endif
        }
        direct=gadd(direct,cookTorranceDir(n,base,orm.z,orm.y,f0,nv,dir,energy));
    }
#else
    direct=keyLight(n,base,orm.z,orm.y,f0,nv);
#endif
    int3 groove=crossFX(n,axisT);
    int3 proj=toEye-productFX(groove,innerFX(groove,toEye));
    int lenProj=lengthFX(proj);
    int3 target=normalFX(proj);
    if(lenProj<13422)target=productFX(target,unitRatio(lenProj,13422));
    int3 bent=normalFX(mixFX(n,target,fxMul(fxMul(strength,strength),FX-weighted(650,orm.y))));
    int3 R=normalFX(mixFX(reflectionFX(toEye,bent),bent,fxMul(orm.y,orm.y)));
    int level=orm.y<=fxK(150)?toFX(gdiv(gfromFX(orm.y),metric(75))):
        2*FX+toFX(gdiv(gfromFX(orm.y-fxK(150)),gfromFX(28521267)));
    level=clamp(level,0,6*FX);
    uint row=uint(level)>>27;
    G3 reflection=gmix(panorama(R,row),panorama(R,min(6u,row+1u)),gfromFX(level&(FX-1)));
    int4 lut=integral(nv,effectiveRough(orm.y));
    int3 ks=mixFX(f0,max(FX-orm.y,f0),fifthFX(FX-nv));
    G3 diffuse=timesFX(panorama(n,7),productFX(productFX(FX-ks,FX-orm.z),base));
    G3 spec=compensate(timesFX(reflection,environmentOnce(f0,orm.z,lut)),f0,lut.z);
#ifdef DOWNLIGHTS
    int3 bounce=productFX(productFX(base,triplet(280,200,138)),clamp(fxK(450)-weighted(550,n.y),0,FX));
    G3 ambient=gadd(wideFX(bounce),gadd(scaleFX(diffuse,fxK(340)),scaleFX(spec,fxK(610))));
    return gadd(scaleFX(gadd(direct,ambient),orm.x),scaleFX(emission,fxK(2200)));
#elif defined(FIXTURES)
    G3 ambient=gadd(scaleFX(diffuse,fxK(480)),scaleFX(spec,fxK(560)));
    return gadd(scaleFX(gadd(direct,ambient),orm.x),scaleFX(emission,fxK(1650)));
#else
    return gadd(direct,gadd(scaleFX(gadd(diffuse,spec),orm.x),emission));
#endif
}
// The tone curve reaches white below 8. Bound the argument there
// before squaring so valid HDR energy cannot overflow the polynomial.
#ifdef FRAME_MASTER
static G3 masterLight;
static bool hasLight;
void recordLight(G3 light){masterLight=light;hasLight=true;}
#else
void recordLight(G3 light){}
#endif
int3 tone(G3 light,int exposure){
    recordLight(light);
    G3 x=gmin(gi(8),scaleFX(gmax(light,GZERO),exposure));
    G3 num=gmul(x,gadd(gmul(metric(2510),x),metric(30)));
    G3 den=gadd(gmul(x,gadd(gmul(metric(2430),x),metric(590))),metric(140));
    return unitRGB(gdiv(num,den));
}
#ifdef DERMIS
G3 skinLight(int3 n,int3 base,int3 orm,G3 pointMM,int2 geometry){
    int nv=clamp(innerFX(n,toEye),0,FX);
    G3 a=(G3)0,b=(G3)0;
    [loop]for(uint i=0;i<2u;i++){
        int width=i==0?max(fxK(290),orm.y-fxK(95)):min(fxK(880),orm.y+fxK(190));
        G3 lobe=keyLight(n,base,0,width,fxK(28),nv);
        if(i==0)a=lobe;else b=lobe;
    }
    G3 p=g2(gabs(pointMM.x),pointMM.y);
    int zone=metricRamp(54,86,pointMM.z);
    uint2 lip=glength(gdiv(gsub(p,g2(GZERO,gi(-66))),g3(gi(24),gi(10),GONE)));
    uint2 nose=glength(gdiv(gsub(p,g2(gi(13),gi(-40))),g3(gi(9),gi(5),GONE)));
    int vermilion=FX-toFX(gsmooth(metric(710),metric(1060),lip));
    int alar=FX-toFX(gsmooth(metric(540),metric(1100),nose));
    int helix=fxMul(fxMul(metricRamp(72,80,p.x),metricRamp(-61,-42,p.y)),FX-metricRamp(4,17,p.y));
    int thin=clamp(helix+fxMul(zone,vermilion+alar),0,FX);
    int thickness=fxMul(FX-geometry.y,thin);
    int scatter=clamp(fxK(240)+weighted(470,thickness)+weighted(220,fxMul(thin,geometry.x-FX/2)),0,FX);
    int nl=innerFX(n,fixedDirection());
    int3 diffusion=productFX(mixFX(triplet(320,296,273),triplet(440,240,160),thin),scatter);
    int3 rolloff=unitRGB(gdiv(wideFX(nl+diffusion),wideFX(FX+diffusion)))-clamp(nl,0,FX);
    int3 transmit=productFX(triplet(320,76,33),fxMul(thickness,fxMul(max(0,-nl),max(0,-nl))));
    G3 ambient=timesFX(panorama(n,7),productFX(base,fxK(140)+weighted(510,orm.x)));
    ambient=gadd(ambient,scaleFX(panorama(reflectionFX(toEye,n),3),weighted(23,orm.x)));
    G3 direct=scaleFX(gmix(a,b,metric(640)),fxK(410)+weighted(490,orm.x));
    int3 body=productFX(productFX(base,productFX(rolloff,fxK(680))+transmit),orm.x);
    return timesFX(gadd(gadd(direct,ambient),wideFX(body)),triplet(910,890,880));
}
#endif
#ifdef SHEEN
G3 fabricLight(G3 light,int3 n,int3 base,int3 orm,int edge,int kind){
    int3 L=fixedDirection(),H=normalFX(L+toEye);
    int nl=clamp(innerFX(n,L),0,FX),nv=clamp(innerFX(n,toEye),0,FX),nh=clamp(innerFX(n,H),0,FX);
    int invAlpha=toFX(gdiv(GONE,gfromFX(max(fxK(160),fxMul(orm.y,orm.y)))));
    int D=fxMul(fxMul(2*FX+invAlpha,powerFX(FX-fxMul(nh,nh),invAlpha>>1)),21361415);
    int Vnl=unitRatio(nl,max(1342,4*(nl+nv-fxMul(nl,nv))));
    int3 lint=kind==15?triplet(370,370,390):triplet(51,53,57);
    int3 direct=productFX(fxMul(D,Vnl),keyColor());
    G3 indirect=scaleFX(panorama(n,7),fxMul(orm.x,fxK(80)+weighted(850,powerFX(FX-nv,fxK(3100)))));
    G3 key=keyLight(n,base,orm.z,orm.y,fxK(40),nv);
    G3 bed=gmix(key,light,gfromFX(fxK(480)+weighted(200,orm.x)));
    G3 coated=timesFX(bed,FX-productFX(lint,fxK(240)+(edge>>1)));
    return scaleFX(gadd(coated,timesFX(gadd(wideFX(direct),indirect),lint)),fxK(720)+weighted(280,orm.x));
}
#endif
int3 shade(Surface s,int3 n,int3 base,int3 orm,G3 emission,int3 outer,int2 coat,int kind,int2 geometry){
    int3 L=fixedDirection();
    int edge=FX-clamp(innerFX(outer,toEye),0,FX);
    G3 light=(G3)0;
#ifdef CLEARCOAT
    G3 film=(G3)0;
    int savedStrength=strength;
    int3 savedTint=edgeTint,savedTangent=axisT;
    [loop]for(uint i=0;i<(coat.x>0?2u:1u);i++){
        if(i==1){strength=0;edgeTint=FX;axisT=perpendicular(outer);}
        G3 contribution=illuminate(i==0?n:outer,i==0?base:fxK(40),i==0?orm:int3(orm.x,coat.y,FX),
                                    gmul(emission,i==0?GONE:GZERO),s.position);
        if(i==0)light=contribution;else film=contribution;
    }
    strength=savedStrength;edgeTint=savedTint;axisT=savedTangent;
#else
    light=illuminate(n,base,orm,emission,s.position);
#endif
#ifdef DERMIS
    if(kind==24)light=skinLight(n,base,orm,gmul(s.position,gi(1000)),geometry);
#endif
#ifdef ORGANIC_LIGHT
    if(kind==10){
        int nl=innerFX(n,L);
        int wrap=unitRatio(max(0,nl+fxK(380)),fxK(1380))-clamp(nl,0,FX);
        int scatter=fxMul(fxMul(max(-nl,0),max(-nl,0)),FX-geometry.y);
        int t=fxMul(wrap,fxK(440)+weighted(400,geometry.x))+weighted(700,scatter);
        light=gadd(light,wideFX(productFX(productFX(base,triplet(1000,430,280)),fxMul(t,orm.x))));
    }else if(kind==11){
        int spec=innerFX(outer,normalFX(triplet(-340,450,820)+toEye));
        light=gadd(light,wideFX(productFX(triplet(2800,2600,2300),powIntegerFX(spec,275))));
    }else if(kind==13){
        int3 dye=int3(rootFX(base.x),rootFX(base.y),rootFX(base.z));
        light=gadd(light,wideFX(productFX(dye,weighted(290,fxMul(cubeFX(edge),orm.x)))));
    }else if(kind==12){
        int h=innerFX(normalFX(s.tangent+productFX(n,fxK(75))),normalFX(L+toEye));
        int glow=fxMul(powIntegerFX(FX-fxMul(h,h),28),orm.x);
        light=gadd(light,wideFX(productFX(triplet(80,55,42),glow)));
    }
#endif
#ifdef SHEEN
    if(kind==15||kind==16||kind==19||kind==20||kind==21)light=fabricLight(light,n,base,orm,edge,kind);
#endif
#ifdef DIFFUSION
    if(s.diffusion.x>=0&&lightCount==0){
        int3 H=normalFX(L+toEye);
        int3 f0=kind==24?fxK(28):mixFX(fxK(40),base,orm.z);
        int3 F=mixFX(f0,FX,fifthFX(FX-clamp(innerFX(toEye,H),0,FX)));
        int3 flux=productFX(productFX(productFX(FX-F,base),FX-orm.z),productFX(keyColor(),42722830));
        if(kind==24)flux=productFX(productFX(flux,triplet(910,890,880)),fxK(410)+weighted(490,orm.x));
        int3 transport=max(s.diffusion,0)-clamp(innerFX(n,L),0,FX);
        light=gmax(GZERO,gadd(light,wideFX(productFX(flux,transport))));
    }
#endif
#ifdef SPOT
    G3 delta=gsub(positionCode(raw_spotCenter),s.position);
    int3 wi=directionFX(delta,uint2(4295,0));
    int falloff=toFX(gsmooth(gread(raw_outerCos),gread(raw_innerCos),gfromFX(innerFX(-wi,readFX(raw_spotAxis)))));
    if(falloff>0&&innerFX(wi,n)>0){
        G3 intensity=scaleFX(positionCode(raw_spotIntensity),falloff);
        G3 energy=gdiv(intensity,gadd(gdot(delta,delta),gread(raw_sourceRadius2)));
        light=gadd(light,cookTorranceDir(n,base,orm.z,orm.y,mixFX(fxK(40),base,orm.z),clamp(innerFX(n,toEye),0,FX),wi,energy));
    }
#endif
#ifdef CLEARCOAT
    if(coat.x>0){
        int F=fxK(40)+weighted(960,fifthFX(edge));
        light=gadd(scaleFX(light,FX-fxMul(coat.x,F)),scaleFX(film,coat.x));
    }
#endif
    return tone(light,fxK(800));
}
#ifdef GROOM
int falloffHair(int r,int gloss,uint hundredths){
    uint factor=uint(fxMul(gloss,fxMul(r,r)));
    uint2 p=opticalProduct(factor,hundredths);
    // Exponents beyond 28 have zero contribution at Q4.27.
    return p.y>=88u?0:decayFX((p.y*10737418u)+(p.x/400u)+(p.y*96u+(p.x%400u))/400u);
}
int3 hairLight(int3 base,int3 n,int3 T,int3 orm,int3 L,int3 intensity){
    int3 H=normalFX(L+toEye);
    int3 primary=normalFX(T-productFX(n,fxK(105))),secondary=normalFX(T+productFX(n,fxK(173)));
    int gloss=toFX(gdiv(GONE,gfromFX(max(fxK(80),fxMul(orm.y,orm.y)))));
    int R=falloffHair(innerFX(H,primary),gloss,2700u);
    int TRT=falloffHair(innerFX(H,secondary),gloss,850u);
    int dotLT=clamp(innerFX(L,T),-FX,FX);
    int cylinder=rootFX(FX-fxMul(dotLT,dotLT));
    int wrap=unitRatio(max(0,innerFX(n,L)+fxK(530)),fxK(1530));
    int3 dye=int3(rootFX(base.x),rootFX(base.y),rootFX(base.z));
    int3 spec=productFX(triplet(910,960,1060),weighted(53,R))+productFX(productFX(triplet(1150,860,670),dye),weighted(270,TRT));
    return productFX(productFX(productFX(base,fxK(620))+spec,fxMul(weighted(720,wrap)+fxK(280),cylinder)),intensity);
}
int3 fiberShade(int3 n,int3 T,int3 base,int3 orm){
    int3 key=hairLight(base,n,T,orm,normalFX(triplet(-430,910,780)),triplet(1080,1000,980));
    int3 edge=hairLight(base,n,T,orm,normalFX(triplet(770,550,-670)),triplet(560,610,700));
    G3 fill=timesFX(panorama(n,7),productFX(base,fxK(460)+weighted(320,FX-orm.x)));
    int3 scatter=productFX(base,fxMul(rootFX(orm.x),fxK(610)+weighted(340,FX-abs(innerFX(n,toEye)))));
    return tone(gadd(scaleFX(gadd(wideFX(key+edge),fill),orm.x),wideFX(scatter)),fxK(1320));
}
int fiberCoverage(int a,uint2 pixel,uint chart){
    // Decimal coefficients 6711056/10^8, 583715/10^8, 52982/1000.
    uint phase=pixel.x*288237660u+pixel.y*25070368u;
    uint noise=gmul(metric(52982),uint2(phase,0)).x;
    uint salt=chart+1u;
    salt=(salt^(salt>>13))*0x85ebca6bu;
    salt=(salt^(salt>>16))*0xc2b2ae35u;
    int rank=int((noise+(salt&0xffffff00u))>>5);
    int band=max(13422,min(fxK(340),2*min(a,FX-a)));
    int alpha=clamp(FX/2+unitRatio(a-rank,band),0,FX);
    return ((alpha*4+FX/2)>>27)*(FX/4);
}
#endif
#ifdef EYES
int4 eyeColor(Surface s,int3 n,int3 orm,int kind){
    int3 ray=refractionFX(toEye,n,97541953);
    G3 q=timesFX(splatG(metric(15780)),n);
    uint2 z=gmax(GZERO,gsub(q.z,metric(13680)));
    uint2 distance=gdiv(z,gfromFX(max(fxK(30),-ray.z)));
    G3 hit=gxy(gadd(q,gmul(wideFX(ray),distance)));
    uint2 radius=glength(hit);
    int2 unit=directionFX(hit,GZERO).xy;
    int angle=polarTurn(unit)>>4;
    int r=phaseG(gmul(radius,uint2(683565276u,0)));
    int fine=fxSin(phaseG(gmul(radius,uint2(1025347913u,0))));
    int striae=fxK(740)+weighted(120,fxSin(73*angle+phaseG(gmul(radius,uint2(410139165u,0)))))
        +weighted(90,fxSin(131*angle+cycles(fine)))+weighted(90,fxCos(194*angle+r));
    int3 iris=productFX(triplet(40,18,9),fxMul(striae,FX-weighted(800,toFX(gsmooth(metric(4600),metric(5900),radius)))));
    int incidence=toFX(gunit(gmul(gdot(hit,wideFX(triplet(450,-860,0))),metric(250))));
    iris=productFX(iris,FX+weighted(880,incidence));
    iris=mixFX(fxK(2),iris,toFX(gsmooth(metric(2180),metric(2420),radius)));
    int3 sclera=productFX(triplet(360,325,276),FX-productFX(triplet(270,530,540),metricRamp(7,14,gabs(q.x))));
    int3 c=mixFX(iris,sclera,toFX(gsmooth(metric(5540),metric(6350),radius)));
    uint2 lid=gadd(q.y,gmul(metric(15),gmul(q.x,q.x)));
    c=productFX(c,fxMul(fxK(570)+weighted(430,orm.x),FX-weighted(740,toFX(gsmooth(metric(720),metric(5300),lid)))));
    int3 R=reflectionFX(toEye,n);
    int2 panel=abs(R.xy-int2(fxK(-325),fxK(383)));
    int glint=R.z>=fxK(100)?fxMul(FX-fractionRamp(115,170,panel.x),FX-fractionRamp(81,127,panel.y)):0;
    int alpha=mixFX(fxK(990),fxK(640),toFX(gsmooth(metric(5780),metric(6550),radius))).x;
    G3 spec=panorama(R,1);
    if(kind==30){
        G3 h=gdiv(hit,metric(15780));
        uint2 vertical=gmul(gabs(h.y),metric(1500));
        uint2 slit=gadd(gdiv(gmul(gabs(h.x),gi(6)),s.layer.y),gmul(vertical,vertical));
        uint2 len=glength(h);
        int3 gold=mixFX(triplet(1000,540,35),triplet(320,71,10),toFX(gsmooth(metric(170),metric(800),len)));
        int variation=fxMul(striae,fxK(1200)-weighted(700,toFX(h.y)));
        gold=productFX(gold,fxMul(variation,FX-weighted(950,toFX(gsmooth(metric(680),metric(910),len)))));
        c=productFX(mixFX(fxK(3),gold,toFX(gsmooth(metric(870),GONE,slit))),fxK(450)+weighted(550,orm.x));
        c+=weighted(950,glint);
        spec=scaleFX(spec,fxK(35));alpha=FX;
    }else{
        c+=productFX(triplet(590,630,690),glint);
        spec=scaleFX(spec,fxK(14));
    }
    recordLight(gadd(wideFX(c),spec));
    return int4(unitRGB(gadd(wideFX(c),spec)),alpha);
}
#endif
#ifdef REFRACTION
int3 glassColor(Surface s,int3 n,int3 base,int rough,int opacity,int fresnel){
    uint2 eta=s.transmission.x,film=s.transmission.z;
    int3 ray=refractionFX(toEye,n,toFX(gdiv(GONE,eta)));
    uint2 advance=gdiv(s.transmission.y,gfromFX(max(fxK(1),-innerFX(n,ray))));
    G3 exitPoint=gadd(s.position,gmul(wideFX(ray),gmul(advance,metric(1))));
    Matrix m=raw_viewProjection;
    G3 projected=gadd(gread3(m.col[3]),gadd(gmul(gread3(m.col[0]),exitPoint.x),
        gadd(gmul(gread3(m.col[1]),exitPoint.y),gmul(gread3(m.col[2]),exitPoint.z))));
    G3 ndc=gdiv(g2(projected.x,gneg(projected.y)),projectionW(exitPoint));
    G3 origin=g2(gread(raw_viewport.x),gread(raw_viewport.y));
    G3 dims=g2(gread(raw_viewport.z),gread(raw_viewport.w));
    G3 offset=gmul(dims,gmul(GHALF,gadd(GONE,ndc)));
    G3 at=gadd(origin,gmin(gsub(dims,GHALF),gmax(GHALF,offset)));
    uint w,h;behind.GetDimensions(w,h);
#ifdef FRAME_MASTER
    uint2 corner=uint2(coord16(at.x),coord16(at.y))>>16;
    G3 linearBackground=(G3)0;
    [unroll]for(uint sampleIndex=0;sampleIndex<4;sampleIndex++){
        uint2 address=corner*2+uint2(sampleIndex&1,sampleIndex>>1);
        linearBackground=gadd(linearBackground,fixedPixel(behind.Load(int3(address,0))).xyz);
    }
    linearBackground=gmul(linearBackground,uint2(1073741824u,0));
#else
    uint3 v=filterCode(behind,uint2(coord16(at.x),coord16(at.y)),uint2(w,h),0).rgb;
    int3 under=int3((v/255u)*2048u+((v%255u)*2048u+127u)/255u);
    #endif
    int a=toFX(gdiv(gsub(GONE,film),gadd(GONE,film)));
    int b=toFX(gdiv(gsub(film,eta),gadd(film,eta)));
    int mu=clamp(innerFX(toEye,n),0,FX);
    int cosFilm=rootFX(clamp(FX-toFX(gdiv(gfromFX(FX-fxMul(mu,mu)),gmul(film,film))),0,FX));
    int3 phases=productFX(cosFilm,int3(59055800,FX/2,80238859));
    int3 fringe=productFX(2*fxMul(a,b),int3(fxCos(phases.x),fxCos(phases.y),fxCos(phases.z)));
    int aa=fxMul(a,a),bb=fxMul(b,b);
    int3 filmF=unitRGB(gdiv(wideFX(aa+bb+fringe),wideFX(FX+fxMul(aa,bb)+fringe)));
    int3 F=mixFX(filmF,FX,fresnel);
    int3 R=reflectionFX(toEye,n);
    G3 spec=gmix(panorama(R,0),panorama(R,1),gfromFX(unitRatio(rough,fxK(75))));
#ifdef FRAME_MASTER
    G3 radiance=gadd(timesFX(timesFX(linearBackground,mixFX(FX,base,opacity)),FX-F),timesFX(spec,F));
    recordLight(radiance);
    return unitRGB(radiance);
#else
    int3 trans=productFX(productFX(under,mixFX(FX,base,opacity)),FX-F);
    return unitRGB(gadd(wideFX(trans),timesFX(spec,F)));
#endif
}
#endif
int3 displayFX(int3 color){
    uint3 rgb=quantizeDisplay(uint4(uint3(clamp(color,0,FX))<<4,0u),255u).rgb;
    return int3(rgb*526344u+((rgb*8u+127u)/255u));
}
int4 grey(int x){return int4(x,x,x,FX);}
int4 sectionColor(Surface s){
    uint mask=s.layer.z.y;
    int d=min((mask&1u)?s.dist.x:2*FX,min((mask&2u)?s.dist.y:2*FX,(mask&4u)?s.dist.z:2*FX));
    int edge=FX-fractionRamp(150,1100,d);
    uint2 bias=metric(((s.id>>8)&255u)>127u?580:-580);
    G3 axis=g2(GONE,bias);
    int phase=phaseG(gmul(gdot(s.uv,axis),gi(500)));
    uint2 width=gmul(gadd(gabs(gdot(uvDx,axis)),gabs(gdot(uvDy,axis))),gi(500));
    int ink=fxMul(FX-fractionRamp(40,140,abs(phase-FX/2)),FX-toFX(gsmooth(metric(130),GHALF,width)));
    int3 tint=mixFX(triplet(96,111,131),triplet(810,480,210),s.metal);
    int tag=int((s.id>>16)&255u)*526344;
    int3 face=productFX(mixFX(tint,s.base,fxK(570)),fxK(840)+weighted(160,tag)-weighted(340,ink));
    face=mixFX(face,triplet(23,19,16),edge);
    return int4(passIndex==0?face:displayFX(face),FX);
}
void material(Surface s,bool front,out int4 result){
    result=0;
    toEye=(flags&4u)?directionFX(gsub(positionCode(raw_cameraVector),s.position),GZERO):readFX(raw_cameraVector);
    int kind=s.layer.z.x==0u?-int(s.layer.z.y):0;
    bool hair=kind==23;
    int alpha=FX;
    if(flags&1u)textureAddress(s.uv);
    if(hair){
        alpha=materialAt(baseMap).a;
        if(passIndex!=0&&passIndex!=1&&passIndex!=15&&alpha<fxK(380)){result=-1;return;}
        if(!front)s.normal=-s.normal;
    }
    if(passIndex==17){result=int4(materialAt(flowMap).rgb,FX);return;}
    if(passIndex==15){result=grey(hair?alpha:0);return;}
    if(passIndex==4){result=int4(int3((s.id>>uint3(0,8,16))&255u)*526344,FX);return;}
    if(passIndex==3){
        uint2 depth=gsub(GONE,s.depth);
        if(flags&8u)depth=gdiv(gmul(depth,s.clipW),gread(raw_nearClip));
        result=grey(toFX(gunit(depth)));return;
    }
    int3 n=normalFX(s.normal);
    int3 outer=n;
    edgeTint=s.edgeTint;strength=0;axisT=perpendicular(n);
    if(passIndex==2){result=int4((n+FX)>>1,FX);return;}
    if(passIndex==1){
        int edge=FX-fractionRamp(120,870,min(s.dist.x,min(s.dist.y,s.dist.z)));
        int3 face=productFX(triplet(140,240,320),fxK(450)+weighted(550,clamp(innerFX(n,toEye),0,FX)));
        result=int4(mixFX(face,triplet(520,910,960),edge),FX);return;
    }
    if(passIndex==14){
        int3 up=readFX(raw_cameraUp);
        int3 vn=int3(innerFX(n,crossFX(up,toEye)),innerFX(n,up),innerFX(n,toEye));
        result=int4((vn+FX)>>1,FX);return;
    }
    if(lessG(GZERO,s.layer.z)){result=sectionColor(s);return;}
    if(passIndex==5){
        G3 cell=gmul(s.uv,gi(64));
        int2 d=abs(phaseG(cell).xy-FX/2);
        int3 tile=((cell.x.y+cell.y.y)&1u)?triplet(850,890,900):triplet(130,180,220);
        result=int4(max(d.x,d.y)>=fxK(460)?triplet(980,530,170):tile,FX);return;
    }
    int2 coat=int2(toFX(s.layer.x),toFX(s.layer.y));
    if(negG(s.layer.x)&&(passIndex==0||passIndex==18||passIndex==19))
        coat=int2(materialAt(tangentMap).a,materialAt(ormMap).a);
    if(passIndex==18){result=grey(coat.x);return;}
    if(passIndex==19){result=grey(coat.y);return;}
    int3 base=s.base;
    int3 orm=int3(FX,s.rough,s.metal);
    G3 emission=wideFX(s.emission);
    int graphAlpha=FX;
    if(flags&1u){
        if(passIndex==11){result=grey(materialAt(geometryMap).r);return;}
        if(passIndex==12){result=grey(materialAt(geometryMap).g);return;}
        if(passIndex==0||passIndex==16||passIndex==7){
#ifdef LINEAR_MAPS
            G4 sampled=linearAt(baseMap);
            if(any(sampled.w))sampled.xyz=gdiv(sampled.xyz,sampled.w);
            int4 surface=int4(narrowFX(sampled.xyz),toFX(sampled.w));
#else
            int4 surface=materialAt(baseMap);
#endif
            base=surface.rgb;
            if(all(s.layer.z==gneg(GHALF)))graphAlpha=surface.a;
        }
        if(passIndex==0||passIndex==16||(passIndex>=8&&passIndex<=10))orm=materialAt(ormMap).rgb;
        if((passIndex==0||passIndex==13)&&any(s.emission>0)){
#ifdef LINEAR_MAPS
            emission=linearAt(emissionMap).xyz;
#else
            emission=wideFX(materialAt(emissionMap).rgb);
#endif
        }
        if(passIndex==0||passIndex==16||passIndex==6){
            int3 map=materialAt(tangentMap).xyz;
            if(passIndex==6){result=int4(map,FX);return;}
            int3 T=normalFX(s.tangent-productFX(n,innerFX(n,s.tangent)));
            int3 B=productFX(crossFX(n,T),s.hand);
            int3 tn=map*2-FX;
            n=normalFX(productFX(T,tn.x)+productFX(B,tn.y)+productFX(n,tn.z));
            int variance=clamp(FX-innerFX(tn,tn)-4027,0,FX);
            if(variance>0){
                int slope=fxMul(orm.y,orm.y);
                orm.y=rootFX(rootFX(min(FX,fxMul(slope,slope)+(variance>>2))));
            }
            int3 flow=0;
            if(flags&128u)flow=materialAt(flowMap).xyz;
            int2 d=flow.xy*2-FX;
            int3 a=productFX(T,d.x)+productFX(B,d.y);
            a-=productFX(n,innerFX(a,n));
            if(lengthFX(a)>13422&&flow.z>0){
                strength=fxMul(flow.z,min(FX,lengthFX(int3(d,0))));
                axisT=normalFX(a);
            }else axisT=normalFX(T-productFX(n,innerFX(T,n)));
#ifdef GROOM
            if(hair){
                T=normalFX(T+productFX(B,weighted(380,tn.x))-productFX(n,innerFX(T,n)));
                result=int4(fiberShade(n,T,base,orm),fiberCoverage(alpha,s.pixel,s.layer.x.y));return;
            }
#endif
        }
    }
    if(passIndex==16){
        int4 lut=integral(clamp(innerFX(n,toEye),0,FX),effectiveRough(orm.y));
        int3 f0=mixFX(fxK(40),base,orm.z);
        int3 once=environmentOnce(f0,orm.z,lut);
        G3 multi=compensate(wideFX(once),f0,lut.z);
        uint2 mean=gmul(gadd(multi.x,gadd(multi.y,multi.z)),uint2(1431655765u,0));
        result=int4(int(uint(once.x+once.y+once.z)/3u),toFX(gunit(mean)),lut.z,FX);return;
    }
    if(passIndex==7){recordLight(wideFX(base));
#ifdef FRAME_MASTER
        result=int4(displayFX(base),graphAlpha);
#else
        result=int4(displayFX(base),FX);
#endif
        return;}
    if(passIndex==8){result=grey(orm.y);return;}
    if(passIndex==9){result=grey(orm.z);return;}
    if(passIndex==10){result=grey(orm.x);return;}
    if(passIndex==13){recordLight(emission);result=int4(displayFX(unitRGB(emission)),FX);return;}
    int opacity=fxMul(s.opacity,graphAlpha);
    int fresnel=fifthFX(FX-clamp(innerFX(n,toEye),0,FX));
    if(flags&2u)orm.x=fxK(720)+weighted(280,orm.x);
#ifdef DOWNLIGHTS
    if(opacity>=FX)orm.x=fxMul(orm.x,contactOcclusion(s,outer));
#endif
    int2 geometry=0;
    if(kind==28){
        int phase=cycles(6*innerFX(n,toEye));
        int3 iridescence=int3(fxCos(phase+cycles(fxK(400))),fxCos(phase+cycles(fxK(2200))),fxCos(phase+cycles(fxK(4400))));
        base=productFX(base,FX+productFX(iridescence,fxK(180)));
    }
#ifdef EYES
    if(kind==26||kind==30){result=eyeColor(s,outer,orm,kind);return;}
#endif
    if(kind==10||kind==24)geometry=materialAt(geometryMap).rg;
    int3 color=shade(s,n,base,orm,emission,outer,coat,kind,geometry);
#ifdef REFRACTION
    if(lessG(GONE,s.transmission.x)){result=int4(glassColor(s,n,base,orm.y,opacity,fresnel),FX);return;}
#endif
    result=int4(color,opacity+fxMul(FX-opacity,fresnel));
}
StructuredBuffer<uint4> spans:register(t14);
StructuredBuffer<uint> candidates:register(t15);
StructuredBuffer<Triangle> rasterFaces:register(t16);
StructuredBuffer<uint> sources:register(t17);
StructuredBuffer<uint> linearByte:register(t13);
RWTexture2D<uint> colorOut:register(u0);
RWTexture2D<uint> depthLo:register(u1);
RWTexture2D<uint> depthHi:register(u2);

RWTexture2D<uint> faultPixel:register(u3);
#ifdef FRAME_MASTER
RWTexture2D<uint4> sceneLinear:register(u4);
#endif
G3 cornerBasis(Corner p){return g3(p.x,p.y,p.z);}
uint2 from60(uint2 v){
    return addWide(uint2((v.y<<4)|(v.x>>28),v.y>>28),uint2((v.x>>27)&1u,0));
}
uint2 edgeSlope(int coefficient,uint2 area){
    uint2 r=divWide(uint2(uint(abs(coefficient))<<8,0),area);
    return coefficient<0?gneg(r):r;
}
G3 edgeSlopes(int3 diff,uint2 area){
    return g3(edgeSlope(diff.x,area),edgeSlope(diff.y,area),edgeSlope(diff.z,area));
}
G3 blendAttribute(G3 a,G3 b,G3 c,G3 weights){
    return gadd(gmul(a,weights.x),gadd(gmul(b,weights.y),gmul(c,weights.z)));
}
int3 interpolateFX(int3 a,int3 b,int3 c,int3 weights){
    return productFX(a,weights.x)+productFX(b,weights.y)+productFX(c,weights.z);
}
G3 uvGradient(G3 dw,G3 f,uint2 scale,G3 u,G3 v,G3 r){
    uint2 sum=gadd(dw.x,gadd(dw.y,dw.z));
    G3 delta=gsub(dw,gmul(f,sum));
    return gdiv(blendAttribute(u,v,r,delta),scale);
}
int edgeDistance(uint2 numerator,uint2 rate){
    // Beyond two pixels both ink profiles vanish identically.
    int d=2*FX;
    if(lessG(numerator,shiftWide(rate)))d=toFX(gdiv(numerator,rate));
    return d;
}
Surface attributes(Triangle t,uint vertex,uint3 bary,uint2 pixel,uint2 z){
    Vertex a=vertices[vertex],b=vertices[vertex+1],c=vertices[vertex+2];
    uint2 x=scale31(t.a.invW,bary.x),y=scale31(t.b.invW,bary.y),w=scale31(t.c.invW,bary.z);
    uint3 corrected=baryCodes(x,y,w);
    G3 f=g3(weightedWide(t.a.x,t.b.x,t.c.x,corrected),
            weightedWide(t.a.y,t.b.y,t.c.y,corrected),weightedWide(t.a.z,t.b.z,t.c.z,corrected));
    int3 weight=narrowFX(f);
    Surface s=(Surface)0;
    s.pixel=pixel;
    s.id=a.id;
    s.position=blendAttribute(positionCode(a.position),positionCode(b.position),positionCode(c.position),f);
    s.clipW=projectionW(s.position);
    s.depth=from60(z);
    s.layer=g3(gread(a.layer.x),gread(a.layer.y),gread(a.layer.w));
    s.normal=interpolateFX(readFX(a.normal),readFX(b.normal),readFX(c.normal),weight);
    s.base=rgbFX(a.baseMetal);
    s.metal=scalarFX(a.baseMetal.w);
    s.rough=scalarFX(a.roughness);
    s.edgeTint=readFX(a.edgeTint);
    s.tangent=interpolateFX(rgbFX(a.tangent),rgbFX(b.tangent),rgbFX(c.tangent),weight);
    s.hand=innerFX(int3(scalarFX(a.tangent.w),scalarFX(b.tangent.w),scalarFX(c.tangent.w)),weight);
    s.emission=rgbFX(a.emissionOpacity);
    s.opacity=scalarFX(a.emissionOpacity.w);
#ifdef REFRACTION
    s.transmission=blendAttribute(positionCode(a.transmission),positionCode(b.transmission),positionCode(c.transmission),f);
#endif
#ifdef DIFFUSION
    s.diffusion=interpolateFX(readFX(a.diffusion),readFX(b.diffusion),readFX(c.diffusion),weight);
#endif
    G3 u=pairCode(a.uv),v=pairCode(b.uv),r=pairCode(c.uv);
    s.uv=blendAttribute(u,v,r,f);
    uvDx=uvDy=(G3)0;
    if((flags&1u)||passIndex==1||lessG(GZERO,s.layer.z)){
        G3 wa=gmul(cornerBasis(t.a),from60(t.a.invW));
        G3 wb=gmul(cornerBasis(t.b),from60(t.b.invW));
        G3 wc=gmul(cornerBasis(t.c),from60(t.c.invW));
        uint2 scale=from60(addWide(x,addWide(y,w)));
        int3 xs=int3(t.a.xy.x,t.b.xy.x,t.c.xy.x),ys=int3(t.a.xy.y,t.b.xy.y,t.c.xy.y);
        uint2 area=edgeAt(t.a.xy,t.b.xy,t.c.xy);
        G3 dx=blendAttribute(wa,wb,wc,edgeSlopes(ys.yzx-ys.zxy,area));
        G3 dy=blendAttribute(wa,wb,wc,edgeSlopes(xs.zxy-xs.yzx,area));
        uvDx=uvGradient(dx,f,scale,u,v,r);
        uvDy=uvGradient(dy,f,scale,u,v,r);
        G3 num=gmul(f,scale),rate=gadd(gabs(dx),gabs(dy));
        s.dist=int3(edgeDistance(num.x,rate.x),edgeDistance(num.y,rate.y),edgeDistance(num.z,rate.z));
    }
    return s;
}
uint packSurface(int4 color,uint under){
    uint4 code=uint4(clamp(color,0,FX))<<4;
    if(passIndex==0 && (flags&64)){
        uint4 prev=(under>>uint4(0,8,16,24))&255u;
        uint4 bg=uint4(linearByte[prev.r],linearByte[prev.g],linearByte[prev.b],linearByte[256+prev.a]);
        uint k=0x80000000u-code.a;
        code.a=0x80000000u;
        [unroll]for(uint i=0;i<4;i++){
            uint stepValue=scale31(uint2(max(code[i],bg[i])-min(code[i],bg[i]),0),k).x;
            code[i]=code[i]>=bg[i]?code[i]-stepValue:code[i]+stepValue;
        }
    }
    uint4 v=passIndex==0?quantizeDisplay(code,255):quantizeLinear(code,255);
    return v.x|(v.y<<8)|(v.z<<16)|(v.w<<24);
}
[RootSignature(MATERIAL_ROOT)]
[numthreads(4,4,1)]
void raster(uint3 group:SV_GroupID,uint3 lane:SV_GroupThreadID){
    uint block=(group.x>>1)+(group.y>>1)*32767u;
    uint n,stride;
    spans.GetDimensions(n,stride);
    if(block>=n)return;
    uint4 span=spans[block];
    uint2 pixel=span.zw+lane.xy+(group.xy&1u)*4;
    uint sampleId=group.z;
    uint2 addr=passIndex==0?pixel*2+uint2(sampleId&1,sampleId>>1):pixel;
    uint width,height;colorOut.GetDimensions(width,height);
    if(addr.x>=width||addr.y>=height)return;
    // D3D standard four-sample pattern, in 1/256 pixel units.
    int2 offset=sampleId==0?int2(96,32):sampleId==1?int2(224,96):sampleId==2?int2(32,160):int2(160,224);
    int2 pos=int2(pixel*256)+(passIndex==0?offset:128);
    uint2 depth=uint2(depthLo[addr],depthHi[addr]);
    uint rgba=colorOut[addr];
#ifdef FRAME_MASTER
    G4 accum=fixedPixel(sceneLinear[addr]);
#endif
    [loop]for(uint i=span.x;i<span.y;i++){
        uint index=candidates[i];
        Triangle t=rasterFaces[index];
        int2 a=t.a.xy,b=t.b.xy,c=t.c.xy;
        uint2 u=edgeAt(b,c,pos),v=edgeAt(c,a,pos),s=edgeAt(a,b,pos);
        if(!covered(u,c-b)||!covered(v,a-c)||!covered(s,b-a))continue;
        uint3 f=baryCodes(u,v,s);
        uint2 z=weightedWide(t.a.depth,t.b.depth,t.c.depth,f);
        if(atLeast(z,depth))continue;
        uint face=sources[index];
        graphInvalid=false;
        Surface attr=attributes(t,face&0x7fffffffu,f,pixel,z);
#ifdef FRAME_MASTER
        hasLight=false;masterLight=(G3)0;
#endif
        int4 color=0;material(attr,(face>>31)==0,color);
        if(graphInvalid)InterlockedMin(faultPixel[uint2(0,0)],addr.y*width+addr.x);
        if(color.w<0)continue;
        if(passIndex==0 && (flags&32) && (uint(color.a+FX/8)>>25u)<=sampleId)continue;
#ifdef FRAME_MASTER
        if(!hasLight)masterLight=wideFX(color.xyz);
        uint2 opacity=(flags&32u)?GONE:gfromFX(color.a);
        G4 src=g4(gmul(masterLight,opacity),opacity);
        if(passIndex==0&&(flags&64u))src=gadd4(src,gscale4(accum,gsub(GONE,opacity)));
        accum=src;
        if(graphInvalid)InterlockedMin(faultPixel[uint2(0,0)],addr.y*width+addr.x);
#endif
        rgba=packSurface(color,rgba);
        depth=z;
    }
#ifdef FRAME_MASTER
    sceneLinear[addr]=binaryPixel(accum);
#endif
    colorOut[addr]=rgba;
    depthLo[addr]=depth.x;
    depthHi[addr]=depth.y;
}
