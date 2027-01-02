// A 2x2 coverage mask has a centroid on the 1/12-texel lattice.
// Keep distances exact, including ties between neighboring charts.
cbuffer Settings : register(b0) { uint padding : packoffset(c13.y); }
Texture2D<uint> addresses : register(t1);
StructuredBuffer<uint> weight : register(t2);
Texture2D<uint4> padBase : register(t6);
Texture2D<uint4> padNormal : register(t8);
Texture2D<uint4> padOrm : register(t9);
Texture2D<uint4> padEmission : register(t10);
Texture2D<uint4> padGeometry : register(t11);
RWTexture2D<uint4> baseOut : register(u0);
RWTexture2D<uint4> normalOut : register(u1);
RWTexture2D<uint4> ormOut : register(u2);
RWTexture2D<uint4> emissionOut : register(u3);
RWTexture2D<uint4> geometryOut : register(u4);
#ifdef FLOW_MAP
Texture2D<uint4> padFlow : register(t15);
RWTexture2D<uint4> flowOut : register(u6);
#endif

uint radius2(int2 offset,uint mask){
    int2 center=int2(uint2(countbits(mask&10u),countbits(mask&12u))*6u/countbits(mask))-3;
    int2 d=12*offset+center;
    return uint(d.x*d.x+d.y*d.y);
}
// 9 donors, 4 subsamples, Q26 weights and 16-bit channels.
// Sum maximum is below 2^48. Two radix-65536 limbs plus carries.
struct Sum { uint4 lo; uint4 hi; };
void accumulate(inout Sum sum,uint4 pixel,uint w){
    uint4 v=pixel*(w&65535u)+sum.lo;
    sum.hi+=pixel*(w>>16)+(v>>16);
    sum.lo=v&65535u;
}
uint4 average(Sum sum,uint total){
    if(total==0u)return 0u;
    uint4 rem=sum.hi,result=0u;
    [loop] for(int k=15;k>=0;--k){
        uint4 next=(rem<<1)|((sum.lo>>k)&1u);
        uint4 take=uint4((rem>>31)!=0u || next>=total);
        rem=next-take*total;
        result=(result<<1)|take;
    }
    uint4 diff=total-rem;
    return result+uint4(rem>diff || (rem==diff && (result&1u)!=0u));
}
[numthreads(8,8,1)]
void pad_chart(uint3 tid:SV_DispatchThreadID) {
    int2 p=int2(tid.xy);
    if(addresses[p]!=0u) {
        baseOut[p]=padBase[p]; normalOut[p]=padNormal[p]; ormOut[p]=padOrm[p];
        emissionOut[p]=padEmission[p]; geometryOut[p]=padGeometry[p];
#ifdef FLOW_MAP
        flowOut[p]=padFlow[p];
#endif
        return;
    }
    int pad=int(padding);
    uint best=0xffffffffu;
    int2 nearest=p;
    [loop] for(int y=-pad;y<=pad;y++) {
        [loop] for(int x=-pad;x<=pad;x++) {
            int2 q=p+int2(x,y);
            uint mask=addresses[q]>>28;
            if(mask==0u)continue;
            uint r=radius2(int2(x,y),mask);
            if(r<best){best=r;nearest=q;}
        }
    }
    Sum base=(Sum)0,normal=(Sum)0,orm=(Sum)0,emission=(Sum)0,geometry=(Sum)0,grain=(Sum)0;
    uint total=0u;
    if(best!=0xffffffffu){
        [loop] for(int i=-1;i<=1;i++){
            [loop] for(int j=-1;j<=1;j++){
                int2 q=nearest+int2(i,j);
                uint mask=addresses[q]>>28;
                if(mask==0u)continue;
                uint d=radius2(q-p,mask);
                uint w=weight[max(d,best)-best]*countbits(mask);
                total+=w;
                accumulate(base,padBase[q],w);accumulate(normal,padNormal[q],w);
                accumulate(orm,padOrm[q],w);accumulate(emission,padEmission[q],w);
                accumulate(geometry,padGeometry[q],w);
#ifdef FLOW_MAP
                accumulate(grain,padFlow[q],w);
#endif
            }
        }
    }
    baseOut[p]=average(base,total);normalOut[p]=average(normal,total);
    ormOut[p]=average(orm,total);emissionOut[p]=average(emission,total);
    geometryOut[p]=average(geometry,total);
#ifdef FLOW_MAP
    flowOut[p]=average(grain,total);
#endif
}
