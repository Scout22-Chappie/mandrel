// Each word carries two base-65536 coefficients, intercept then slope.
// The largest per-limb sum is below 2^31 even at the maximum row width.
StructuredBuffer<uint2> rows : register(t0);
StructuredBuffer<uint> spans : register(t1);
RWTexture2D<uint> target : register(u0);

[numthreads(64,1,1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint width, height;
    target.GetDimensions(width,height);
    if (tid.x >= width) return;
    uint2 range = rows[tid.y];
    uint best[LIMBS];
    [unroll] for (uint k=0; k<LIMBS; ++k) best[k]=0xffffffffu;
    uint color=0;
    [loop] for (uint i=range.x; i<range.y; i+=4+LIMBS) {
        uint lo=spans[i], hi=spans[i+1];
        if (tid.x < lo || tid.x > hi) continue;
        uint t=spans[i+2] ? hi-tid.x : tid.x-lo;
        uint depth[LIMBS];
        uint carry=0, bias=16384;
        bool nearer=false;
        [unroll] for (uint j=0;j<LIMBS;++j) {
            uint coeff=spans[i+4+j];
            uint v=(coeff & 65535) + t*(coeff >> 16) + carry;
            carry=v>>16;
            depth[j]=v & 65535;
            uint shifted=depth[j]+bias;
            bias=shifted>>16;
            uint digit=shifted & 65535;
            if (digit!=best[j]) nearer=digit<best[j];
        }
        if (nearer) {
            [unroll] for(uint m=0;m<LIMBS;++m) best[m]=depth[m];
            color=spans[i+3];
        }
    }
    target[tid.xy]=color;
}
