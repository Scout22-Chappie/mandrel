# 材质图、16 位烘焙与工业金属光学

## 来源与验收

从几何到灯光都从零构造。禁止使用第三方成品，包括 CC0 网格、人体模板、服装、家具、道具、照片、PBR 包和环境素材。导入和图像节点仅用于本人提供且有权使用的输入。验收样本要保留原始数学式、笔画、场景、设备和测量报告，置于忽略目录。测试在 target 下动态构造。

有材质图时，离屏渲染用浮点程序灯棚产生环境光和 GGX 预滤波。顶层 `studio_yaw_deg` 可旋转灯棚，也能为纯几何工程显式选择该灯棚。原有 [Studio Small 08](../assets/README.md) 只留给未指定灯棚且无图的旧工程用于 IBL 和历史对照。它提供复杂环境反射，程序灯棚提供可重复的位置和强度。二者光分布不同，替换历史基准需独立对照。

## 最小工程

保存为 `target/chip.json`。单片用于测试工艺，不作为正式资产。

```json
{
  "bake":{"resolution":512,"seed":18,"ao_samples":4,"ao_radius":0.02,"edge_width":0.001,
    "observation":{"distance_mm":360,"fov_y_deg":40,"height_px":1080}},
  "materials":[{"id":"panel","color":[118,76,42],"roughness":0.54,"self_ao_only":true,
    "graph":{"nodes":{
      "p":{"op":"local_mm"},
      "x":{"op":"component","input":"p","axis":"x"},
      "stripe":{"op":"wave","input":"x","period":4},
      "paint":{"op":"color","srgb":[24,95,112]},
      "gloss":{"op":"scalar","value":0.25},
      "depth":{"op":"scalar","value":0.09},
      "ridge":{"op":"multiply","a":"stripe","b":"depth"}
    },"outputs":{"height_mm":"ridge"},
    "layers":[{"id":"ink","mask":"stripe","blend":"mix","channels":{"base_color":"paint","roughness":"gloss"}}]}}],
  "parts":[{"part_id":"tile","material":"panel","shape":{"type":"box","size":[0.1,0.08,0.02],"bevel":{"radius":0.004,"segments":5}}}]
}
```

```powershell
mandrel bake target/chip.json --adapter warp
mandrel inspect target/chip.json
mandrel render target/chip.json --adapter warp --view front -o target/chip.png
mandrel export target/chip.json -o target/chip.glb
```

Rhai 工程返回同一结构的 map，可以用函数构造重复子图和图层。图引用使用同一材质内的节点 ID。每个节点最多生成一条寄存器定义，字符串 ID 不进入 HLSL。循环、悬空输入、断开的节点、类型混用及无效尺度分别在建场时拒绝。上限为 256 个节点、32 层、48 层引用。受限自定义节点 `polynomial` 对标量 input 应用 1 到 8 阶多项式，coefficients 从常数项开始。禁止注入任意 HLSL。

| 目的 | 节点与坐标 |
|---|---|
| 常量 | scalar 和 vector 用 value，color 用 srgb 字节三元组，image 返回纹理引用 |
| 表面 | local_mm 静止局部毫米，uv 为 UV0 加零，surface_normal 为局部单位法线，curvature、occlusion、thickness、elevation 读取烘焙信号 |
| 数学 | component、add、subtract、multiply、min、max、abs、invert、clamp01、luma、mix、smooth、curve、gradient |
| 图案 | noise 指定 coord、period、seed，wave 指定 input 和 period，tile 用 size、joint、stagger，distance 为球面有符号距离 |
| 投影 | project 用 origin 和正交单位轴 u、v，warp 叠加向量 offset。sample 取 image、coord、period，可选 triplanar 和以输入纹素计的 blur |
| 绘制 | stroke 取 coord、三元组数组 points、radius、hardness。cubic 开启分段三次 Bézier。UV 笔画 z 为零，局部笔画以毫米计，可以跨 UV 岛，也可能穿透薄片 |

用 `outputs` 写通道，然后按 layers 顺序通过共享标量 mask 做 mix、add、multiply 或 screen。支持 base_color、emissive 颜色，roughness、metallic、ao、height_mm、opacity、clearcoat、clearcoat_roughness 标量和切线 normal 向量。未覆盖的通道沿用基础烘焙。高度用切平面中心差分生成法线，显式 normal 会替换原来的切线法线。颜色以线性浮点合成，输出 sRGB 基色与自发光，线性 ORM 存储遮蔽、粗糙度、金属度。GLB 使用 UV0 和与烘焙同位深的 PNG，透明图集单独使用 RGBA 与 BLEND，可叠加清漆，不能混用旧式印花。高度、曲率、厚度等辅助量没有独立 glTF 核心槽。位深与颜色传输见下节。

## 自制样本与观测

`mandrel swatch source.rhai -o source.png` 接收返回 `#{width:2,height:1,linear:[[0.3,0.1,0.1],[0.4,0.2,0.1]]}` 这类对象的脚本。行主序 RGB 各分量在 0 到 1 内，输出 16 位 sRGB PNG。image 读取相对工程路径的 JPEG 或 8/16 位 RGB(A) PNG，忽略原图 alpha。可指定 `"delight":true` 估计慢变照明，`"quilt":{"size":256,"patch":64,"seed":31}` 用重叠匹配和环绕混合扩展样本。该算法不能从单图精确分离高光阴影，也不保证完全消除重复。

inspect.sampling 报告每件的 px_per_mm、可推断的图案尺寸、每周期纹素和预期屏幕像素。低于两个样点提示风险。UV 或任意变形坐标不给出虚假的毫米估计。manifest 的 statistics.seams 对平滑接缝两侧有覆盖的基色采样，报告 sRGB8 误差和未覆盖数。按目标距离和纹理带宽选 atlas_resolutions。`check` 按需检查覆盖区域、重新载入的贴图与随机噪声占比。单色件可以与其他结构化表面共用图集。纹理阈值仅用于独立检查。

照片投影节点 photo_blend、单视和联合几何拟合及可选的表面扩散参数见 [人像和投影](PHOTO_FIT.md)。这些颜色节点也适用于其他静止物体。

## 会话、复用与局限

- `mandrel mcp` 先 new 或 load。material_graph 接受 material，material_edit 接受 material、可选 node 和 value。省略 node 时 value 为完整 graph。使用 checkpoint、undo 和 save 保存可重放的 JSON。编辑作用于工程中的显式定义，脚本生成的定义应改脚本。
- scene_edit 以 scope=template、template、id、field、value 更新全部引用，以 scope=part 更新独立部件。field 支持 shape、translate、rotate_deg、material。scope=instance 使用 id、translate 移动单个实例，或以 slot、material 重映射该放置。自由平移不能与 attach 同用。
- share_mesh 允许相同放置定义复用 GLB 网格。只有全部部件显式指定 self_ao_only 且使用图的独立静态工程才做局部烘焙缓存。不能依赖邻接阴影、骨骼、动画、布料、毛发、高模转印、旧式贴花和刻度。使用装配 AO 时保留全场失效。移动不改独立贴图，改一个材质会刷新其图集，改变全局烘焙范围可能使全部失效。设备、设置、源码、几何、UV、图和样本指纹参与校验。独立部件 BVH 或烘焙着色器变更后，旧贴图缓存的着色器摘要会自动失效，需按原工程重新 bake。复用会核对贴图文件摘要。manifest.reused_atlases 给出命中集合。
- GLB 导入保持现有静态几何边界，不恢复第三方材质、动画和骨骼。本轮不改拓扑或拆分原始顶点。蒙皮使用绑定姿态烘焙的 UV。未对接其他游戏引擎。

## 设计参考与许可

以下项目只作算法、数据组织和流程参考。未复制源码、着色器、预制节点或示例资产，因此没有第三方资产或逐文件代码归属转移。

- [Material Maker 图结构](https://github.com/RodZill4/material-maker/blob/bc8ed144edba4229d50913ad485664b7bc40b6af/addons/material_maker/engine/nodes/gen_graph.gd) 和噪声节点，项目 MIT，单文件需另核。
- [ArmorPaint 图层](https://github.com/armory3d/armory/blob/c592c21da588054d8c99e048add7541536c133dc/paint/sources/slot_layer.c) 与 layer_merge.shader，zlib。[MaterialX 标准节点](https://github.com/AcademySoftwareFoundation/MaterialX/blob/main/documents/Specification/MaterialX.StandardNodes.md) 提供类型和运算语义参考，Apache-2.0。此处未实现 MaterialX 文件交换。
- [Material Painter](https://github.com/alla2001/material-painter/tree/f176e6c7d86779d0f944482c11346d772a2291b3) 仅参考架构，GPL-3.0。[Embark Texture Synthesis](https://github.com/EmbarkStudios/texture-synthesis/blob/22825ec4ad259ce2abb238dbe83a53882bd79fd7/lib/src/ms.rs) 用于理解非神经扩展，MIT/Apache-2.0。
- [PlayWeld](https://github.com/scarecr0w12/PlayWeld/blob/main/.agents/skills/materials-textures/SKILL.md)、Scenario 和 MengTo 只参考 UV、通道和跨引擎检查流程。

## 可定向的实体光源和局部验收

给一个实体材质设置非零的 emissive 字节三元组。单独使用自发光只改变该表面的着色和导出材质。要让它照到其他表面，在 shaded 渲染的 CLI、render-set 或 MCP render 参数里加上 `--spot emitter,18,37,1.05`。emitter 是发光部件 ID，后面依次为内半角、外半角和相对强度。两角单位为度，需满足 0 ≤ 内半角 < 外半角 < 90，强度为正有限数。每次渲染可指定一个光锥，不能与 --fixtures 同用。使用 --only 时需包含源部件。

光源从部件世界包围盒中心沿变换后的局部负 Y 轴照射。方向、发光颜色、近场半径和衰减参数在帧报告 lighting.spot 中可查。HLSL 对普通实体表面叠加 Cook-Torrance 直射项，在内外半角间平滑衰减，以包围盒最大边的一半限制近场强度，保留原主光和环境光。它没有遮挡测试、投影阴影或二次反弹，光可以穿过物体。它不为独立的角膜与纤维专用着色路径计算额外照明。相对强度未经光度标定。光锥是渲染选项，不写入 GLB，不修改烘焙结果。对照时固定材质、相机、灯棚和采样设置，仅切换 --spot。

含材质图的正式资产在 `check` 的 `quality_gate.textures.<图集>.distributions.<部件>` 中返回实际有覆盖的所属纹素统计。可对比 luma_std8、roughness_mean、roughness_std、metallic_mean、metallic_ge_half_fraction、ao_mean 和 rms_slope。基色明度按 sRGB8 计，粗糙度、金属度与遮蔽使用归一化线性值。metallic_ge_half_fraction 为金属度至少 0.5 的纹素比例，不能直接当成磨损面积。共享 UV 实例读所属网格的记录。统计用于发现大面积异常斑驳或磨损，统计结果不会阻止普通导出。

## 多层空间的透视相机与顶灯

用世界坐标放置视点时，`--view macro --camera x,y,z,yaw,pitch --fov 65 --size 1280 --height 816` 中前三个数是眼睛位置，单位米。视野为垂直角度，零角度朝负 Z，正 yaw 转向负 X，正 pitch 低头。相机近截面为 25 mm。沿用 `--span` 时前三个数仍为被摄目标位置。两种模式互斥。锚点相机沿用原定义。

`--downlights fixture` 选取可见且使用指定发光材质的 1 至 32 个部件。适用于向世界负 Y 照射的顶灯，需要 shaded 通道，不能与 --spot、--fixtures 混用。颜色由材质发光常量指定，近场尺寸和光强取决于部件世界包围盒。渲染器从每个光源中心向下栅格化不透明几何的线性距离图，单灯分辨率 640×640，比较九个邻域采样。遮挡范围为向下 0.035 至 12 米。从相机视点额外输出一张世界位置图，用于估计附近表面的接触遮蔽。该步骤共用原有几何顶点缓冲和相机，不修改 PBR 贴图。固定方向补光和近似漫反射补偿用于观察剖切面。灯光不作流明标定，选中的发光材质、透明件与发卡不投射顶灯阴影，同图集的其他不透明结构仍参与深度测试。有限分辨率、偏移和屏幕外结构会造成误差。该选项和接触遮蔽不随标准 GLB 导出。诊断 AO 通道依旧是烘焙结果。

同一图集包含大舱板和窄装饰件时，可设 `bake.min_chart_px`，范围 0.75 至 16。装箱会为每个岛保留该数量的短边像素，同时等比缩放两轴，保留拓扑、顶点对应关系、权重和形变，并从最终 UV 计算切线。长条岛可能因此占满图集，此时会返回 atlas_full。该参数无法保证任意弯曲或细长区域都有采样覆盖，仍需通过实际烘焙的 uncovered_island 检查。

## 16 位位深与工业金属光学

在工程的 `bake` 中设置 `"bit_depth":16` 或 `"bit_depth":8`。省略时取 16。其它输入返回 `invalid_bake`。切换位深、设备或烘焙程序后重新执行 bake。旧清单若不带位深字段，需重新执行 bake 后再导出。可从 manifest 顶层读取 bit_depth、adapter 和 covered_texels。比较设备时为两份相同工程分别保留 .maps 目录。

- DirectCompute 以 float 运算。覆盖 ID 仍为 R32_UINT，PBR 通道在写入 UNORM 时量化，扩边全程保持对应精度。16 位模式各颜色分量用两字节，4K 的单个 RGBA16 缓冲占 128 MiB，使用多张图、扩边和 mip 链时要计入额外显存。
- PNG 存储大端样本。基色和自发光按 sRGB 编码。上传时先把 16 位 RGB 按分段 sRGB 函数解码为线性 UNORM16，再生成 mip。8 位路径使用硬件 sRGB。透明度、清漆遮罩、法线、ORM、流向和几何图保持线性。ORM 依次为遮蔽、粗糙度和金属度。GLB 直接嵌入 PNG 字节。目标查看器可能把 16 位 PNG 降为 8 位。离屏成片和诊断截图仍为 RGB8。
- 统计 *_std8、接缝误差及直方图沿用 0 到 255 的等效尺度，16 位分量除以 257 后参与计算。法线斜率用未截位的分量求比。ranges 保留整数 min_rgb8、max_rgb8，并增加归一化 min、max。`mandrel check scene.json --adapter warp` 使用指定设备检查新生成的纹素，`mandrel check scene.json` 从已有贴图读回。两者均只统计实际覆盖表面。

### 材质与图

以下材质可放入使用 UV 烘焙的工程，长度单位为毫米。请让齿轮局部 Y 轴与主轴重合，原点放在车削中心。

```json
{
  "id": "turned",
  "color": [226, 167, 81],
  "metallic": 1.0,
  "roughness": 0.19,
  "edge_tint": [255, 229, 183],
  "anisotropy": {"flow":"radial", "strength":0.74, "rotation_deg":0},
  "graph": {
    "nodes": {
      "p":{"op":"local_mm"},
      "r":{"op":"distance","coord":"p","center":[0,0,0],"radius":0.1},
      "tool":{"op":"wave","input":"r","period":0.24},
      "depth":{"op":"scalar","value":0.002},
      "h":{"op":"multiply","a":"depth","b":"tool"},
      "width":{"op":"curve","input":"tool","points":[[0,0.46],[1,0.81]]},
      "angle":{"op":"scalar","value":0.0}
    },
    "outputs":{"height_mm":"h","anisotropy":"width","anisotropy_rotation":"angle"}
  }
}
```

| flow | 高光展宽方向 |
|---|---|
| linear | 静止局部 +X 投影到表面，适合直纹拉丝 |
| radial | 从局部 Y 轴朝外，适合同心圆沟槽 |
| circumferential | 绕 Y 轴的周向，适合圆柱表面 |
| tangent | UV0 切线方向 |

strength 取 0 到 1。正角从切线朝副切线旋转。材质 rotation_deg 用度，图的 anisotropy_rotation 为标量弧度。图通道可替代基础值或通过图层遮罩混合，旋转应与强度一起使用。方向是展宽的轴，实际沟槽与其垂直。局部轴在法线方向上投影退化时没有首选方向。使用 `--pass anisotropy` 检查流向。按 [Khronos 各向异性扩展](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_anisotropy) 编码，线性 RG 解码为 2×RG−1，B 为最终强度，旋转已烘入方向。GLB 共享 UV0，扩展强度为 1，旋转取规范默认值 0。

### 光学和对照

- edge_tint 为 sRGB 字节三元组，转换成线性系数后乘在约 82° 的 Schlick 反射率上。白色为中性。使用 [OpenPBR 的 F82 近似](https://github.com/AcademySoftwareFoundation/OpenPBR/blob/main/index.html)，直接光和环境预积分使用同一校正基函数。它不代替实测光谱折射率。
- 程序灯棚由软边灯带、冷暖轮廓光、吸光板与地平线构成。镜面预滤波分层从 1024×512 到 512×256、256×128。粗糙度节点为 0、0.075、0.15、0.3625、0.575、0.7875、1。镜面首层直接读原分辨率，积分层各用 256 个重要性样本。旧无图工程仍可使用原有环境源。
- GGX 在两个切向上使用不同宽度及高度相关 Smith 遮蔽。环境镜面用弯曲反射方向近似。多重散射以方向反照率 E 和 F0 的 Turquin 系数补偿。白炉诊断 `--pass furnace` 的 RGB 依次给出白色单位环境下单散射镜面均值、补偿后镜面均值及 E，使用线性显示值，不含色调映射或漫反射。各向异性表面使用等效粗糙度查询 LUT。烘焙子样本和运行时缩小过滤的平均法线长度用于估计方差，增加有效粗糙度。实际极细纹理仍需足够的纹素与观察距离验证。
- 透明介质可用 `"metallic":0,"opacity":0.05,"refraction":{"ior":1.76,"thickness_mm":0.64,"coating_ior":1.38}`。表面按 Snell 定律折射，依据局部平行薄板厚度从不透明场景的 MSAA 解析结果取样。默认膜折射率 1.38，按 550 nm 四分之一波膜近似三个波段，设为 1 表示无膜。屏外内容、多层递归、焦散和精确光谱均不在此模型中。GLB 使用 KHR_materials_ior 和透明混合，屏幕折射、镀膜、F82、灯棚和白炉诊断属于本机渲染功能。

## 0.1.1 程序化表面

下列节点均在同一张图内引用输入。标量节点名和向量节点名是字符串，固定参数直接写数值。平面算子读取 XY，需要其他投影时先用 `project`。长度以输入坐标的单位计。下表按毫米域说明，所有随机场显式提供无符号 32 位 `seed`。

| 节点 | 参数与输出 |
|---|---|
| `world_mm` | 绑定态世界位置乘以 1000。可跨部件布置重力污迹。含世界坐标或照片投影的场景不使用平移独立缓存，使用该材质的多个实例不能通过 `share_mesh` 共用同一份 UV。移动后重烘。 |
| `combine` | `x,y,z` 各引用一个标量，返回向量。 |
| `rotate2d` | `coord` 绕 `center:[x,y]` 旋转，默认中心为原点。`angle` 引用弧度标量，正值逆时针旋转坐标，图案相对表面反向转动。保留 Z。 |
| `repeat`、`cell_id` | `coord,pitch,seed`。周期数组为正的二维或三维长度，二维保留 Z。可用 `stagger` 将奇数行沿 X 错开 0 到 1 个周期。省略时不偏移。可用同维正整数数组 `count` 限定以原点为中心的阵列，范围外相对最外的中心继续量距。`repeat` 返回相对单元中心的坐标，`cell_id.input` 直接引用该重复节点得到单元随机标量。 |
| `fbm` | `coord,period,octaves,lacunarity,gain,ridge,seed`。叠加 2 到 8 层平滑值噪声，频率倍率大于 1，幅度倍率在 (0,1]。开启 `ridge` 后将折返峰平方，并以前一层信号调制下一层。按幅度和归一化。 |
| `voronoi` | `coord,period,dimensions,jitter,seed`。维数为 2 或 3，抖动范围 [0,1]。返回以周期为单位的 F1、F2−F1 和最近晶粒的随机 ID。第二分量在晶界处为零，乘周期可得两段距离的毫米差，不能把该差值当成到分界面的垂距。 |
| `streak` | `coord,period,direction,stretch,seed`。沿非零三维向量拉伸三倍频层的噪声场，拉伸倍数大于 1。方向正负对称，用世界高度渐变限制流挂的起止位置。 |
| `panel_grid` | `coord,size:[宽,高],groove,chamfer,seed`。可选 45° 切角 `miter`、上下边三角缺口 `notch` 和沿长轴二分的深度 `subdiv`（0 到 3），默认均为零。输出板内为正的缝边距离、0 到 1 的线性斜坡、叶板 ID。把斜坡乘以与倒角宽度相同的毫米值可得 45° 坡面。主板以原点为中心。 |
| `hex_grid` | `coord,pitch,wall,seed`。周期为相邻中心的距离，壁宽小于周期。输出中心距离、扣掉半壁宽的边距和单元 ID。壁内为负。 |
| `sdf2d` | `coord,shape`。内部为负，零为轮廓。`rounded_rect` 用全尺寸 `size:[宽,高]` 与 `radius`，`chamfer_rect` 用全尺寸与 `chamfer`，`capsule` 只取全尺寸。`chevron` 取中心线跨度与高度 `size` 以及全笔宽 `stroke`，宽为高的两倍时两臂为 45°。`ring` 取中心线半径 `radius` 与全宽 `stroke`。 |
| `stencil` | `coord,text,height,stroke,spacing`。文本以输入原点为中心，Y 向上，最多 128 个字符，支持 A–Z、0–9、空格和 `- . / : +`。中心线字高跨 12 格，每字前进 10 格再加非负字距。按线段距离和笔宽生成 0 到 1 遮罩，沿用内置技术字形。 |

### 高度、磨损和遮蔽

下例可直接替换最小工程中的 `graph`。间距与坡宽按小样尺寸设置。应用到米级墙体时，先查看 `inspect.sampling.parts` 再调整尺度。

```json
{
  "nodes": {
    "p": {"op":"world_mm"},
    "plates": {"op":"panel_grid","coord":"p","size":[64,48],"groove":2,"chamfer":1.5,"miter":4,"subdiv":1,"seed":19},
    "ramp": {"op":"component","input":"plates","axis":"y"},
    "depth": {"op":"scalar","value":1.5},
    "h": {"op":"multiply","a":"ramp","b":"depth"},
    "convex": {"op":"relief_curvature"},
    "wear": {"op":"smooth","input":"convex","range":[0.03,0.26]},
    "exposure": {"op":"relief_ao"},
    "dirt": {"op":"invert","input":"exposure"},
    "steel": {"op":"color","srgb":[193,197,199]},
    "oil": {"op":"color","srgb":[37,28,23]},
    "metal": {"op":"scalar","value":0.98}
  },
  "outputs":{"height_mm":"h"},
  "layers":[
    {"id":"lip","mask":"wear","blend":"mix","channels":{"base_color":"steel","metallic":"metal"}},
    {"id":"residue","mask":"dirt","blend":"mix","channels":{"base_color":"oil"}}
  ]
}
```

编译器提取所有写入 `height_mm` 的节点、层及相关遮罩。中心采样保留这些寄存器给着色阶段复用，四个邻点只执行高度依赖子图。每个切向按该三角面的 UV 雅可比向两侧各走半个输出纹素，同步更新世界、局部和 UV 坐标。几何输入沿用中心样点。各方向的实际毫米跨度参与法线差分。法线与 ORM 仍按每纹素四个子样本积分。

- `relief_curvature` 为按各轴步长归一化的负二阶差分均值，限制到 [−1,1]，凸正凹负。它是随采样尺度变化的磨损信号。几何 `curvature` 通道保持原定义。
- `relief_ao` 用两个方向的正二阶差分估计凹陷处可见度，平面为 1。图中引用该节点时，所有图层合成后还会把可见度乘入 ORM 的 R。用反相值调色即可，另写入 `ao` 会重复加深。没有引用时保留既有 AO，便于同机位比较。
- 两种输入都要求存在高度输出，禁止经任何表达式或层遮罩反馈到高度。凹凸只改变着色，不能替代轮廓、真实穿孔或投射阴影的几何体。
- `sampling` 报告基于实际 UV 密度的名义特征，分形取最短周期，流挂取最细横向周期，蜂窝取壁宽与净空的较小值，分板取非零切口、坡宽、缝宽的最小值。局部毫米乘最小绝对缩放，世界毫米直接使用。UV 或不可推断的变形坐标标为 `uv_or_deformed`。噪声阈值、渐变和后续运算可能产生更细的结构，需结合微距实测。

## 0.1.1 清漆与分区照明

### 洁净涂层

基础材质的 `clearcoat.factor` 和 `clearcoat.roughness` 给出初始值，未声明时均为零。材质图的 `outputs` 和任意 `layers[].channels` 都可以用 `clearcoat` 控制外层覆盖强度，用 `clearcoat_roughness` 控制外层 GGX 粗糙度。两者均引用 [0,1] 标量。直接越界的常量在建图时返回 `invalid_graph`，动态计算的最终值越界会在回读时触发 `bake_miss`，附部件、面和纹素。单独提高粗糙度不会产生清漆强度。

以下图可替换最小工程中的 graph。在相邻板块间改变清漆高光宽度，在嵌缝上降低外层覆盖。底色与金属度仍由基材决定。

```json
{
  "nodes": {
    "p":{"op":"local_mm"},
    "grid":{"op":"panel_grid","coord":"p","size":[54,38],"groove":2,"chamfer":2,"miter":4,"seed":51},
    "face":{"op":"component","input":"grid","axis":"y"},
    "id":{"op":"component","input":"grid","axis":"z"},
    "gap":{"op":"invert","input":"face"},
    "gloss":{"op":"curve","input":"id","points":[[0,0.12],[1,0.28]]},
    "coat":{"op":"scalar","value":0.89},
    "edge":{"op":"scalar","value":0.1},
    "matte":{"op":"scalar","value":0.51}
  },
  "outputs":{"clearcoat":"coat","clearcoat_roughness":"gloss"},
  "layers":[{"id":"recess","mask":"gap","blend":"mix","channels":{"clearcoat":"edge","clearcoat_roughness":"matte"}}]
}
```

- 图集中使用基础清漆或任一清漆通道时，自动输出 `clearcoat.png`，命名图集使用 `<atlas>.clearcoat.png`。这是与烘焙位深一致的线性 RGB PNG。R 为最终强度，G 为最终粗糙度，B 为零。旧单通道清漆遮罩需要重新烘焙。
- 两个标量在计算阶段共用几何图和自发光图的临时 alpha，经过同一套四点积分与扩边。载入 D3D 时分别打包在法线和 ORM 的 alpha，保持基色透明度独立。双层 GGX 使用几何法线计算外层反射，用菲涅耳项衰减下层。用 `--pass clearcoat`、`--pass clearcoat_roughness` 查看线性灰度。
- 含清漆的已烘焙材质使用 `KHR_materials_clearcoat`。两个因子均为 1，`clearcoatTexture` 和 `clearcoatRoughnessTexture` 指向同一纹理，避免重复乘入基础值。未烘焙的纯几何材质保留基础因子。不要依赖旧的 GLB 纹理数量或硬编码索引。

### 舱内外不同的遮蔽尺度

```json
{
  "resolution":2048, "bit_depth":16, "seed":91, "ao_samples":4,
  "ao_radius":0.13, "edge_width":0.004,
  "atlas_resolutions":{"shell":4096,"flight":2048},
  "atlas_ao_radius":{"shell":0.85,"flight":0.068}
}
```

把该对象放在工程的 `bake` 下。半径以米计，按接收表面所属图集选择。未列出者使用 `ao_radius`，非有限值、零、负数与未知图集名均被拒绝。清单中的 `statistics.ao_radius` 记录实际半径。厚度归一化也采用该图集的尺度。分区不隔离几何，邻近的其他图集仍可遮挡。半透明部件整体跳过装配射线，包含有透明度图的部件。这一判断按材质进行，不模拟局部透射率或彩色投影。

`--downlights` 只从阴影光栅化中剔除选中的灯具材质，主画面仍显示灯具。建议将遮光板和不透明灯壳使用独立材质。灯具仍从包围盒中心发光，控制厚度不会改变光源位置。

### 参考图的覆盖与补全

PNG RGB/RGBA 支持 8 和 16 位，颜色按 sRGB 解码，alpha 按直通线性覆盖率解释。去光照时积分亮度和有效覆盖，透明像素不参与均值。拼接和双线性过滤在预乘域完成，取样后按覆盖率恢复颜色。photo_blend 将覆盖乘入视角、遮挡与亮度权重，未观测处保留底色。输入文件身份仍按原字节记录。全透明输入无法做去光照。

在 Studio 锁定相机后运行 `{"op":"material_from_reference","region_px":[10,12,64,48],"roughness":0.55}`。将返回的 graph 放入原生材料，保留相对图像路径。区域为补全底色的采样窗口，投影依据整张图及相机。粗糙度、金属度是显式先验，颜色估计未分离所有阴影与镜面高光。

## 参考区域校准

Studio `material_from_reference` 取原图 `region_px`，可提供 `neutral`（含 `region_px` 和 `reflectance`）及 `confidence_path`。中性区域用于估计曝光和白平衡。16 位置信图依据有效覆盖、曝光和局部清晰度，不能消除反射与遮挡的不确定性。图像节点的 `photometric_weight` 需要开启 `delight` 并关闭拼接。此工作流仍依赖原格式浮点计算。

## 0.5.5 表面笔画与接缝

将 [刻槽](../examples/surface/groove.json)、[喷漆磨损](../examples/surface/paint-wear.json)、[焊道](../examples/surface/weld.json) 和 [复核命令](../examples/surface/review.json) 复制到含 fixture.png 的新输出目录。进入目录后运行

```powershell
mandrel inspect groove.json
mandrel bake groove.json --adapter hardware
mandrel studio review.json
mandrel export groove.json -o groove.mgb
```

surface_stroke 输出标量。part 选定独立 UV 的材质所属部件。segments 每项以原三角面的有序 vertices 和两个 barycentric 三元组定义。Studio path_material 导出 geometry 指纹，原生手工编写可以省略。指纹包含以毫米表达的局部点、变换和有序三角面，位置量化至纳米。原生坐标以米输入，笔刷以变换后的毫米计量。radius_mm 为半高半径，hardness 范围 [0,1)，通过平滑阶跃控制过渡带。邻面绕共边展开，按面索引访问局部段。曲面路径与可达边界见下文 0.5.6 说明。

底色、粗糙度、金属度和 height_mm 共用图层遮罩。显式 normal 先参与层混合，再减去高度差分斜率并归一化。宏观底漆、中尺度路径和微观固定种子刻纹可分别调整。inspect.sampling 报告半高宽、过渡带、纹素数与指定观察距离的屏幕采样风险。选用独立图集须满足原有 self_ao_only 等条件。

bake.split_uv 按部件名给出分岛数组，每项 faces 选同一原岛的面号，mirror_u 可沿 U 镜像。bake.material_boundaries 可显式声明部件名到有序顶点对列表的映射。manifest 的 statistics.seams 以对应几何边的同一弧长参数向内采样，排除硬边、材质分界、空白扩边和归属错误。旧 sRGB8 字段继续保留。base_color 为 RGB 绝对差均值，ao、roughness、metallic 为单位标量差，normal_deg 使用含手性的世界切线基，height_mm 仅在可用线性高度平面测量。domain 和 reload 区分 GPU 与重新读取的交付图，display_proxy 仅用于显示。无样本为 unmeasured，locations 指向 UV 定位图。

texture_review 需 native_open、锁定相机、有效烘焙和未占用的 directory。用 hardware 输出 part_id、base_color、roughness、metallic、tangent_normal、ao、shaded。crop_px 为 [x,y,w,h]，左右分别是同语义目标或原图与当前通道。可传 `"truth":{"metallic":"previous/metallic.png"}` 标注同相机同语义显示真值。按当前可见部件计算 RGB8 平均绝对差。方向与尺度检测见下文。单图工作流保留 material_from_reference 和 photo_blend 的曝光置信度。观测色、程序补全、用户先验与未知背面分开记录。

## 0.5.6 曲面距离、定向图案与线性母版

surface_stroke 在变换后的毫米坐标中工作。线段内部发出两组平行射线，两个端点发出径向射线。逐面沿共边展开时，把仍然可达的边区间传给下一个三角面，保留各条可行路径。在边界顶点和鞍点按已知最短路程继续传播。每面仅上传与其相关的距离函数、有效半平面及累计路程，着色器按所在面和实际纹素位置求最小值。对同一三角面及有凸共面证明的相邻三角面，可直接计算该平面内线段距离。直角可沿铰边绕行，未连接的面之间没有路径，UV 岛、镜像和变换不改变实际毫米量纲。薄壳靠近边缘时，若沿侧壁的真实路程小于笔刷作用范围，背面可能被实际绕达。

度量对象为当前分片平面网格。展开使用 Q127.128，图求值使用 Q31.32，窗口边界留出 0.000001 mm 的定点舍入裕量。每个窗口按着色器原有的取整规则存成 128 字节，每面索引占 4 字节并按 32 面对齐。inspect 的 graphs.<材质>.surface_strokes.<节点> 输出 faces、records 和 bytes。逐个源传播并直接生成 D3D12 记录链。已知可达顶点距离加该面最长相邻边可作为安全剪枝上界。取消原单节点 128 MiB 预估限制，仍受 32 位记录寻址、实际设备分配及执行时间限制。此实现不提供连续光滑曲面上的解析误差证书。

### 旋转与尺度

使用 [斜向条纹](../examples/surface/oblique.json)、[垂直条纹](../examples/surface/vertical.json)、[点阵](../examples/surface/dots.json) 和 [同相机对照](../examples/surface/review-angles.json)。复制文件及 320×240 的 fixture.png 到新目录后运行

```powershell
mandrel bake oblique.json --adapter hardware
mandrel bake vertical.json --adapter hardware
mandrel studio review-angles.json
```

texture_review 以可见部件为域，采用精确 RGB 众数和有样本支撑的远端色（外侧 0.5%，至少三个像素），或通过 pattern_colors 指定每个通道的 background_rgb 与 ink_rgb。颜色端点均用显示 RGB8。底色在测量半高之前先还原到线性 sRGB，数据通道使用原显示编码。对半对比度区域做八连通分析，合并各连通域自身的二阶矩。近圆形单元改查整体布局，方形点阵还可按近邻方向的四倍角求轴线。axis_deg 自图像水平向右顺时针增加，普通无向轴以 180° 为周期，方阵以 90° 为周期。跨轴和沿轴都用双线性剖面插值定位半高交点。无效样本会切断剖面。完整可见的 Sobel 邻域可为碎片方向投票。微弱色差信号需要空间结构支持。通常要求连续三个完整单元。只有成对单元时，另查至少两组不同起点及相位一致性并报告 pooled_visible_pairs。两种方式均要求至少四个间隔样本且中位绝对偏差不超过周期的五分之一。不能从完全遮挡处恢复未知图案。宽度和节距单位为原图像素。

没有同语义 truth 时只报告 footprint。提供真值后，error.pattern 给出最短轴角差、宽度与节距差、周期比和均方根半径比。颜色不足、对称图案方向不唯一、欠采样或重复不足时相应字段为 null。半径比描述可见图案的整体分布，受裁切影响。普通照片的高光不构成材质真值。多色图案应逐色指定端点，并检查覆盖和可见区域。

### 4K 线性母版

[原生工程](../examples/surface/linear-4k.json) 使用 float32 交换格式、固定种子、原始回读证据和 420000000 字节 GPU 纹理预算。计算仍为整数。准备足够空间保存 4K 原始平面、EXR、MGB 和回读数据。在含 fixture.png 的新目录中运行

```powershell
mandrel bake linear-4k.json --adapter hardware
mandrel export linear-4k.json -o linear-4k.mgb
mandrel studio review-master.json
```

[复核脚本](../examples/surface/review-master.json) 对比磁盘与 maps_from 指定 MGB 的同相机通道。两个输入必须匹配同一线性烘焙契约和设备。普通保存不依赖该复核。
