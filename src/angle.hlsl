// Q0.31 output, one extra angular bit and 16 guard bits on the vector.
// For steps 10 to 30, atan(2^-i) and 2^-i have the same rounded code.
int turnStep(uint i){
    return i>=10u?int((1367130551u+(1u<<i))>>(i+1u)):
      i>=5u?(i==5u?21354465:i==6u?10679838:i==7u?5340245:i==8u?2670163:1335087):
      (i==0u?536870912:i==1u?316933406:i==2u?167458907:i==3u?85004756:42667331);
}
uint2 signedShift(uint2 v,uint count){
    return uint2((v.x>>count)|(count==0u?0u:v.y<<(32u-count)),uint(int(v.y)>>count));
}
int polarTurn(int2 p){
    int angle=0;
    int2 direction=p;
    if(p.y==0)angle=p.x<0?1073741824:0;
    else if(p.x==0)angle=p.y<0?-536870912:536870912;
    else{
        uint2 mag=uint2(abs(p));
        [loop]while(max(mag.x,mag.y)<268435456u)mag*=2u;
        uint2 x=uint2(mag.x<<16,mag.x>>16);
        uint2 y=uint2(mag.y<<16,mag.y>>16);
        [loop]for(uint i=0;i<31u;++i){
            if(!any(y))break;
            bool down=int(y.y)<0;
            uint2 dx=signedShift(y,i),dy=signedShift(x,i);
            x=down?subWide(x,dx):addWide(x,dx);
            y=down?addWide(y,dy):subWide(y,dy);
            angle+=down?-turnStep(i):turnStep(i);
        }
        angle=clamp((angle+1)>>1,0,536870912);
        if(direction.x<0)angle=1073741824-angle;
        if(direction.y<0)angle=-angle;
    }
    return angle;
}
