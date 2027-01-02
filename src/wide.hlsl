// Sign-magnitude register and structured-buffer layout.
struct Wide {uint4 fracWords,whole;};
struct Wide2 {Wide x,y;};
struct Wide3 {Wide x,y,z;};
struct Wide4 {Wide x,y,z,w;};
struct Matrix {Wide4 col[4];};
