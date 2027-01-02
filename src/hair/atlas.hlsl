// Keep all ribbon inputs on the fixed lattice from chart lookup to
// coverage accumulation. Yarn endpoints carry transverse and root phase.
G4 ribbonChannel(int4 v){
    return g4(g3(gfromFX(v.x),gfromFX(v.y),gfromFX(v.z)),gfromFX(v.w));
}
AtlasSample atlasBase(uint address,uint2 pixel,uint2 uv){
    PackedFace f=faces[address-1];
    Program mat=programs[f.part];
    uint3 b=footprintWeights(cornerUV(f,0),cornerUV(f,1),cornerUV(f,2),int2(uv));
    G3 weights=g3(uint2(b.x<<1,b.x>>31),uint2(b.y<<1,b.y>>31),uint2(b.z<<1,b.z>>31));
    uint2 u=gdot(weights,g3(gread(f.yarn[0].x),gread(f.yarn[1].x),gread(f.yarn[2].x)));
    uint2 v=gdot(weights,g3(gread(f.yarn[0].y),gread(f.yarn[1].y),gread(f.yarn[2].y)));
    G3 dye=gread3(mat.baseMetal);
    uint2 slope=gmul(uint2(1717986918u,3u),gdiv(gread(mat.finish.z),gread(mat.finish.y)));
    FiberData fiber=strand(int2(toFX(u),toFX(v)),f.grip.whole.x,toFX(gread(f.brightCut)),
        toFX(gdot(weights,readPoint(f.bend))),hash(f.recess^mat.seed^seed),
        int3(toFX(dye.x),toFX(dye.y),toFX(dye.z)),toFX(gread(mat.emissionRough.w)),
        toFX(gread(mat.finish.w)),toFX(slope));
    AtlasSample t=(AtlasSample)0;
    t.base=ribbonChannel(fiber.base);t.normal=ribbonChannel(fiber.normal);
    t.orm=ribbonChannel(fiber.orm);t.geometry=ribbonChannel(fiber.geometry);
    t.emission.w=GONE;
    return t;
}
