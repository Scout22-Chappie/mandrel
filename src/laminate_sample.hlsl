int3 sampleWoven(YarnPoint taps[5],uint kind,out int2 needle){
    int height[5];
    [loop]for(uint i=0;i<5;i++)height[i]=wovenHeight(taps[i],kind);
    needle=cutSeam(taps[0]);
    return int3(height[1]-height[2],height[3]-height[4],height[0]);
}
