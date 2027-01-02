// Local lengths are in 10 nm units. Profile constants are in micrometres.
// Unitless amounts, pigments and turns use signed Q4.27.
static const int MM=100000;
int um(int v){return v*100;}
int mmFade(int a,int b,int x){
    return cubicCode(unitRatio(max(0,x-um(a)),um(b-a)));
}
int3 pigment(int3 c){return int3(fxK(c.x),fxK(c.y),fxK(c.z));}
int3 modulate(int3 a,int3 b){return int3(fxMul(a.x,b.x),fxMul(a.y,b.y),fxMul(a.z,b.z));}
int3 tint(int3 c,int x){return modulate(pigment(c),x);}
int3 mixColor(int3 a,int3 b,int t){return a+modulate(b-a,t);}
// All consumers reach a constant beyond radius 2.
int profileRadius(int2 p,int2 r){
    return 2*fxLength(unitRatio(p.x,2*r.x),unitRatio(p.y,2*r.y));
}
// exp(-x*x) by range reduction to [0,1/2] and Taylor recurrence.
// Outside five radii the value rounds to zero at 27 fractional bits.
int gaussian(int x,int width){
    int result=0;
    if(abs(x)<5*width){
    int t=unitRatio(x,8*width);
    int z=fxMul(t,t);
    int p=37;
    p=370-fxMul(z,p);p=3329-fxMul(z,p);p=26631-fxMul(z,p);
    p=186414-fxMul(z,p);p=1118481-fxMul(z,p);
    p=5592405-fxMul(z,p);p=22369621-fxMul(z,p);
    p=67108864-fxMul(z,p);p=FX-fxMul(z,p);p=FX-fxMul(z,p);
    [unroll]for(int i=0;i<6;i++)p=fxMul(p,p);
    result=p;
    }
    return result;
}
int zone(int2 q,int2 c,int2 r){
    return fxMul(gaussian(q.x-um(c.x),um(r.x)),gaussian(q.y-um(c.y),um(r.y)));
}
int cupid(int x){return gaussian(x-5*MM,4*MM)-weighted(720,gaussian(x,um(3800)));}
int arcOffset(int x,int coefficient){
    // Only used inside the mouth profile, |x| <= 46 mm.
    int t=unitRatio(x,46*MM);
    return fxMul(4*um(coefficient),fxMul(t,t));
}
// Radius in mm (times MM). All iris masks vanish outside 8 mm.
int eyeRadius(int2 p){
    return fxMul(8*MM,fxLength(unitRatio(p.x,8*MM),unitRatio(p.y,8*MM)));
}
int polarNoise(int angle,int frequency,int z,uint key){
    // Split into the integral cell and its local remainder before
    // multiplying the two periodic coordinates by the radial frequency.
    int2 v=int2(fxCos(angle),fxSin(angle));
    int2 a=(v>>13)*frequency;
    int2 b=((a&16383)<<13)+(v&8191)*frequency;
    int3 cell=int3((a>>14)+(b>>27),z>>27);
    return noiseCode(cell,int3(b,z)&(FX-1),key);
}
int ripple(int phase,int harmonic){return int((uint(phase)*uint(harmonic))&uint(FX-1));}
int irisWave(int angle,int radius,int harmonic){
    return fxSin(ripple(angle,harmonic)+cycles(radius)*2);
}

