// Linear accumulation uses Q31.32. A coverage word stores the owner
// of the most severe error and a mask of all four geometric samples.
G3 graphDirection(Matrix m,G3 v){
    return gadd(gadd(gmul(gread3(m.col[0]),v.x),gmul(gread3(m.col[1]),v.y)),gmul(gread3(m.col[2]),v.z));
}
G3 graphUnit(G3 a){return gmin(GONE,gmax(GZERO,a));}
G3 turnFlow(G3 d,uint2 angle){
    int t=phaseG(gdiv(angle,uint2(1216271633u,6u)));
    uint2 s=gfromFX(fxSin(t)),c=gfromFX(fxCos(t));
    return g3(gsub(gmul(c,d.x),gmul(s,d.y)),gadd(gmul(s,d.x),gmul(c,d.y)),d.z);
}
uint encodeUnit(uint2 x){
    x=gunit(x);
    return (x.y<<31)+(x.x>>1)+((x.x>>1)&x.x&1u);
}
uint4 channels(G4 v){
    return uint4(encodeUnit(v.xyz.x),encodeUnit(v.xyz.y),encodeUnit(v.xyz.z),encodeUnit(v.w));
}
// Alpha^4 + one quarter of the variance, with the variance calculated
// before normalizing the filtered vector. Retain 60 fractional bits
// until the first square root to preserve narrow highlights.
uint2 resolveRough(uint2 rough,G3 normal){
    uint2 m2=gdot(normal,normal);
    uint2 v=gsub(GONE,gunit(m2));
    uint2 result=rough;
    if(any(v)){
        uint2 r2=gmul(rough,rough);
        uint a=encodeUnit(r2)>>1;
        uint2 sum=addWide(opticalProduct(a,a),opticalProduct(encodeUnit(v),1u<<27));
        uint2 one=uint2(0,1u<<28);
        uint root=opticalRoot(atLeast(sum,one)?one:sum);
        uint r=opticalRoot(opticalProduct(root,1u<<30));
        result=uint2(r<<2,r>>30);
    }
    return result;
}
#ifdef GRAPH_EXECUTION
AtlasSample graphSampleSurface(uint addr,uint2 pixel,uint2 uv);
#endif
[RootSignature(MATERIAL_ROOT)]
[numthreads(4,4,1)]
#ifdef GRAPH_EXECUTION
void graph_texel(uint3 thread : SV_DispatchThreadID) {
#elif defined(RIBBON)
void ribbon_texel(uint3 thread : SV_DispatchThreadID) {
#else
void bake_texel(uint3 thread : SV_DispatchThreadID) {
#endif
    uint2 pixel=thread.xy+uint2(0,startY);
    uint2 p=pixel*2;
    uint4 ids=uint4(addresses[p],addresses[p+uint2(1,0)],addresses[p+uint2(0,1)],addresses[p+1]);
    uint mask=0;
    [unroll] for(uint k=0;k<4;k++)if(ids[k]!=0)mask|=1u<<k;
#ifdef LINEAR_MASTER
    uint2 dst=uint2(pixel.x,pixel.y-reservedCode);
    if(mask==0){
        coverageOut[dst]=0;
        baseOut[dst]=0;normalOut[dst]=0;ormOut[dst]=0;
        geometryOut[dst]=0;emissionOut[dst]=0;
#ifdef FLOW_MAP
        flowOut[dst]=0;
#endif
        return;
    }
#else
    if(mask==0){coverageOut[pixel]=0;return;}
#endif
#if defined(FLOW_MAP) || defined(GRAPH_EXECUTION)
    bool full=false;
#else
    bool full=all(ids==ids.x);
#endif
    AtlasSample total=(AtlasSample)0;
    uint2 status=GONE;
    uint owner=0;
    graphInvalid=false;
    [loop]for(uint i=0;i<(full?1:4);i++){
        if(ids[i]==0)continue;
        uint2 uv=sampleUV(pixel,i,full,size);
#ifdef GRAPH_EXECUTION
        AtlasSample t=graphSampleSurface(ids[i],pixel,uv);
#else
        AtlasSample t=atlasBase(ids[i],pixel,uv);
#ifdef FLOW_MAP
        t.flow=turnFlow(t.flow,gread(programs[faces[ids[i]-1].part].flow.z));
#endif
#endif
#ifdef LINEAR_MASTER
        total.height=gadd(total.height,t.height);
#ifdef PREMULTIPLY
        t.base.xyz=gmul(t.base.xyz,t.base.w);
#endif
#endif
        if(graphInvalid)t.normal.w=GHALF;
        if(lessG(t.normal.w,status)||owner==0)owner=ids[i];
        status=gmin(status,t.normal.w);
        total.base=gadd4(total.base,t.base);
        total.normal.xyz=gadd(total.normal.xyz,t.normal.xyz);
        total.orm=gadd4(total.orm,t.orm);
        total.geometry=gadd4(total.geometry,t.geometry);
        total.emission=gadd4(total.emission,t.emission);
#ifdef FLOW_MAP
        total.flow=gadd(total.flow,t.flow);
#endif
        if(graphInvalid)status=GHALF;
        graphInvalid=false;
    }
    uint count=full?1u:countbits(mask);
    uint2 scale=count==1u?GONE:count==2u?GHALF:count==3u?uint2(1431655765u,0):uint2(1073741824u,0);
    uint2 len=glength(total.normal.xyz);
    if(lessG(len,uint2(4295u,0)))status=GHALF;
    G3 n=gdiv(total.normal.xyz,len);
    G4 orm=gscale4(total.orm,scale);
    orm.xyz.y=resolveRough(orm.xyz.y,gmul(total.normal.xyz,scale));
#ifdef LINEAR_MASTER
    coverageOut[dst]=owner|(mask<<28);
    G4 baseValue=gscale4(total.base,scale);
#ifdef PREMULTIPLY
    if(any(total.base.w))baseValue.xyz=gdiv(total.base.xyz,total.base.w);
#endif
    baseOut[dst]=binaryPixel(baseValue);
    ormOut[dst]=binaryPixel(orm);
    geometryOut[dst]=binaryPixel(gscale4(total.geometry,scale));
    emissionOut[dst]=binaryPixel(gscale4(total.emission,scale));
#else
    coverageOut[pixel]=owner|(mask<<28);
    baseOut[pixel]=quantizeDisplay(channels(gscale4(total.base,scale)),maxCode);
    ormOut[pixel]=quantizeLinear(channels(orm),maxCode);
    geometryOut[pixel]=quantizeLinear(channels(gscale4(total.geometry,scale)),maxCode);
    emissionOut[pixel]=quantizeDisplay(channels(gscale4(total.emission,scale)),maxCode);
#endif
#ifdef FLOW_MAP
    G3 d=gmul(total.flow,scale);
    uint2 lengthXY=glength(gxy(d));
    G3 encoded=g3(GONE,GHALF,d.z);
    if(lessG(uint2(4295u,0),lengthXY)){
        encoded.x=gadd(GHALF,gmul(GHALF,gdiv(d.x,lengthXY)));
        encoded.y=gadd(GHALF,gmul(GHALF,gdiv(d.y,lengthXY)));
    }
#ifdef LINEAR_MASTER
    flowOut[dst]=binaryPixel(g4(encoded,gmul(total.height,scale)));
#else
    flowOut[pixel]=quantizeLinear(channels(g4(encoded,GONE)),maxCode);
#endif
#endif
    if(graphInvalid)status=GHALF;
#ifdef LINEAR_MASTER
    normalOut[dst]=binaryPixel(g4(gadd(GHALF,gmul(n,GHALF)),status));
#else
    normalOut[pixel]=quantizeLinear(channels(g4(gadd(GHALF,gmul(n,GHALF)),status)),maxCode);
#endif
}
