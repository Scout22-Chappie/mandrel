int4 sampleKnit(YarnPoint taps[5],uint kind,bool rib){
    int height[5];
    [loop]for(uint i=0;i<5;i++)height[i]=knit(taps[i],kind,rib);
    return int4(height[1]-height[2],height[3]-height[4],height[0],doubleNeedle(taps[0]).y);
}
