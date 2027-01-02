# Mandrel 整数建模与验收

`mandrel-integer.exe` 是同一个 Cargo 工作区中的独立包，可用 cargo build --locked --release --bin mandrel-integer 单独编译。几何、坐标变换、连续曲线、投影和 D3D11 计算着色器都用整数。普通 `mandrel.exe` 也可用 `integer` 子命令调用相同模块。普通构建还包含旧的 Studio、GLB、PBR、烘焙和角色模块。需要排除这些模块时请选择独立构建。Windows CI 对Debug 和 Release 下的两个可执行文件及其静态链接代码执行同一套浮点算术和转换指令审计。

## 从轮廓到文件

在仓库根目录执行。输出必须是新路径，文件名相对当前工作目录解析。

```powershell
cargo build --locked --release --bin mandrel-integer
target/release/mandrel-integer.exe job.json
target/release/mandrel-integer.exe outline outline.json
```

将下面的作业存为 `job.json`。轮廓顶点不重复首点，自动闭合。允许拆分直边、凹多边形和两种绕向。顶点必须互异，当前挤出支持单环，1 个环至多 4096 个顶点。环和厚度单位均为纳米。

```json
{
  "extrude": [
    {"id":"plate","rgb":[166,103,37],"z_nm":[0,800000],
     "ring_nm":[[0,0],[6000000,0],[6000000,2000000],[3000000,2000000],[3000000,4000000],[0,4000000]]}
  ],
  "save":"plate.nm.json",
  "render":{"adapter":"warp","size":[800,600],"origin_nm":[-1000000,-1000000],
            "step_nm":10000,"path":"plate.png"}
}
```

`save`、`render` 都可省略。已有资产用 `"source":"plate.nm.json"` 读入，可以继续挤出、编辑和装配。保存格式 `{"format":"mandrel-nm-1","parts":[...]}` 的每个部件含唯一 `id`、三字节 `rgb`、整纳米三维坐标数组 `vertices_nm` 和从零开始的三角形索引数组 `faces`。不通过 GLB 转换。坐标使用有符号 64 位整数，几何中间量使用任意精度整数，报告中超长整数用十进制字符串。输入只允许整数数值，拒绝小数、指数、负零、重复键、溢出和未知字段。对不能无损处理 64 位整数的客户端，直接传作业文件路径。

`edits` 按顺序执行。矩阵按行给出，结果为矩阵乘原坐标后除以正分母，最后加偏移。要求除法整除。行列式为负时翻转绕序。可选位移上限每次编辑按全体顶点的最大位移平方检查。

```json
{
  "source":"plate.nm.json",
  "edits":[{"part_id":"plate","matrix":[[0,-1,0],[1,0,0],[0,0,1]],"divisor":1,
            "offset_nm":[4000000,0,0],"max_displacement_nm":8000000}],
  "save":"turned.nm.json"
}
```

多件装配可再提供 `"separate":{"part_id":"plate","direction":[1,1,0],"clearance_nm":5000,"max_displacement_nm":9000000}`。固定其他所有部件，将目标沿指定轴移动最少的整格步数，保证其最小轴向投影超过其余部件最大投影至少指定净距。此约束比欧氏最短距离严格。无法满足预算时拒绝。文件写入后重读比对，失败时撤销本次新建的文件。已有路径不覆盖。普通处理始终报告 `quality_status=not_checked`。

## 主程序的几何交换

原生场景也可以保存到整数网格。命令需要明确给出逐顶点三维欧氏误差上限，单位为皮米。零预算只允许恰好落在纳米格上的顶点。

```powershell
mandrel export assembly.json -o evaluation.nm.json --max-error-pm 500 --without-maps
```

输出是当前姿态下的世界坐标、索引、部件 ID 和基础 RGB。反射实例会反转三角形绕序。它不承载动画、纹理、骨架、UV、编辑历史或材质图。量化预算只约束定点网格到纳米格的这一步，不涵盖原工程读取或曲面离散化。写入前检查顶点、量化误差与面的方向，写入后重新读取全文件并逐字段比对，再根据落盘几何报告测量结果。已存在的输出路径会被拒绝。

原生场景的 import 形状可用 `{"type":"import","path":"evaluation.nm.json","node":0}` 读取一个零基部件。省略 `node` 时读入全部部件并保持各自的顶点索引域。导入使用项目中指定的材质，重新展 UV。整数网格本身没有可保留的 UV，故拒绝 `"uv":"preserve"`。主程序保留纹理和传统格式的二进制浮点编码。CPU 的 PE 审计不覆盖动态库、驱动和 GPU 执行，着色器另做指令审计。独立整数入口另有源码及 LLVM IR 门禁。见 [JSON 依赖与验证](../vendor/README.md)。

## 联合约束

可在 `edits` 后使用 `fit`。显式勾选的轴允许整体平移，其他自由度锁定。每条约束对指定顶点坐标与整数轴向量作点积，再求和与 `target_nm` 比较。未指定 `weight` 的约束是精确等式，指定正整数权重的观测以加权残差平方和为目标。以下示例以第一个作业的资产为输入，让 0 号顶点的 X 坐标精确到达 250000 纳米。

```json
{
  "source":"plate.nm.json",
  "fit":{
    "movable":{"plate":{"axes":[true,false,false],"max_displacement_nm":250000}},
    "constraints":[{"terms":[{"part_id":"plate","vertex":0,"axis":[1,0,0]}],"target_nm":250000}]
  },
  "save":"translated.nm.json"
}
```

多部件可用一条约束中的正负轴向量表达相对定位。求解以唯一连续最优解为目标，只有精确落在纳米网格且满足各部件预算时才写出。不同部件可同时变化。无法辨识时返回 `unobservable`，矛盾返回 `constraint_conflict`，分数解返回 `off_lattice`。系统上限为 4096 条约束，平移变量数加硬约束数不超过 96。`fit` 与 `separate` 互斥，防止后续移动破坏硬约束。

## 复核实际资产

以下 `outline.json` 对应第一个作业。以左上边界为原点，X 向右，Y 向下，`step_nm` 为每个像素的世界长度。每个坐标值是原图像素数乘以 `units_per_px`。这里每像素两格，误差最多一格。必须明确给出每个部件及其所有参考边。轮廓检查从磁盘读取网格，提取正交投影并集的内外边界，双向计算整条线的最大误差是否超限。没有图像裁剪。

```json
{
  "source":"plate.nm.json","origin_nm":[-1000000,-1000000],"step_nm":10000,
  "units_per_px":2,"limit_units":1,
  "parts":[{"part_id":"plate","reference":[
    [[200,200],[1400,200]],[[1400,200],[1400,600]],[[1400,600],[800,600]],
    [[800,600],[800,1000]],[[800,1000],[200,1000]],[[200,1000],[200,200]]
  ]}]
}
```

仅检查两组已知线段可用 `mandrel-integer curves contract.json`。字段为 `units_per_px`、`limit_units`、`reference` 和 `candidate`。后两个字段都是线段数组。两个命令均要求上限不超过原图半像素。失败区间端点表示为 `(p ± √q) / d`，`minus` 为真取减号，参数 0 和 1 分别表示一段的起点和终点。检查边界相切、精确零误差和比一纳米更小的有理差值时无需容差。

在普通 MCP 中，`integer_asset`、`integer_outline`、`integer_curves` 的参数均为 `{"path":"作业文件路径"}`。独立程序只接受命令行。

## 整数相机与诊断

`render` 原有 `origin_nm` 和 `step_nm` 继续用于正交。透视时将这两个字段一起换成 `perspective`，不改动模型。以下作业使用上面的 `plate.nm.json`。相机在物体前方 8 毫米，主点位于画面中心，焦距为 800 像素。

```json
{
  "source":"plate.nm.json",
  "render":{"adapter":"warp","size":[800,600],"pass":"base_color","samples":4,
    "path":"perspective.png",
    "perspective":{"eye_nm":[3000000,2000000,-8000000],"rotation_xyzw":[0,0,0,1],
      "units_per_px":2,"principal":[800,600],"focal":1600,"clip_nm":[1000000,20000000]}}
}
```

相机坐标 X 向右、Y 向下、Z 向前。`rotation_xyzw` 为世界到相机的非零整数四元数，不要求单位长度。任意非零倍数表示同一旋转。`principal` 与 `focal` 的单位均为像素除以 `units_per_px`，`clip_nm` 是以纳米表示的闭区间，近面必须为正。像素中心位于半格。可选 `pass` 如下。

| 通道 | 文件及约束 |
| --- | --- |
| `base_color` | 默认，RGBA8 基础色。可选 `samples` 为 1、4、16。多样本在黑底上线性光合成，Alpha 表示覆盖度。 |
| `world_normal` | RGBA8，按绕向确定的世界空间几何面法线，从负一至正一映射到 0 至 255。 |
| `part_id` | RGBA8，部件 ID 按字典序从 1 开始，以 RGB 低字节在前存储，报告附 `palette`。 |
| `depth` | 16 位灰度及 Alpha。必须传入 `depth_nm` 的近远两端，以相机 Z 线性映射到 0 至 65535。正交使用世界 Z。存在可见像素超出范围即拒绝，不截断。 |

后三项仅取单样本。近远面和相机背后裁剪在射线域完成，边界相等仍可见。轮廓复核 `outline` 仍只支持其原有正交范围。

## 单独复算纹理

`mandrel-integer texture texture.json` 或 MCP `integer_texture` 接受以下作业。把字段中的路径替换为同一次烘焙的实际文件。所有输入都在本地读取。

```json
{
  "grade":"production",
  "base_color":"art.maps/finish.base_color.png",
  "normal":"art.maps/finish.normal.png",
  "orm":"art.maps/finish.orm.png",
  "coverage":"art.maps/finish.owners.png",
  "coverage_encoding":"rgba8_le"
}
```

三张信号图必须是相同尺寸、相同位深的静态 8 或 16 位 RGB PNG。新烘焙的 `statistics.owner_map` 记录原始 D3D 覆盖标签，RGBA8 四字节按小端合并为一个整数。也可指定 `coverage_encoding` 为 `gray` 并提供灰度标签图。零为未覆盖。标签不同的相邻位置不连算梯度。`grade` 可设为 `production` 或 `character`。结果按信号列出上下界、分母、是否平方、独占下限及判定。仅验证所给覆盖图内信号，不授予整个资产质量通过状态，也不能单独证明覆盖图来自目标网格。旧贴图缺少标签时需重新烘焙。

## 范围

- `render` 支持不透明正交和透视诊断图。每个像素中心在半格处，Z 小者在前，等深取字典序最小的部件 ID。支持显式 `hardware`、`warp`、`auto`。含子采样后单维 1 至 16384，最多 67108864 样本、1000000 条扫描行区间和 128 MiB 区间数据。无渲染时不创建设备。
- 轮廓检查对部件间接触或重叠投影、纯侧向投影、边界交点无法精确落格的情况返回未决。上限为 2000 个去重投影三角形和每部件 4000000 个线段对。没有据此签发厚度、材质或整件质量证明。
- 整数格式暂不承载旧工程的骨骼、动画、UV、材质图和 PBR。保留所有旧测试和能力清单。验证范围和故障记录见 [整数验收记录](../acceptance/integer.md) 和 [相机与纹理复核](../acceptance/integer-camera.md)。

## 定点实体

作业可同时使用 `solids`、`extrude`、`source` 和 `edits`。采用右手坐标。实体在局部坐标构造，随后的仿射编辑按纳米整数执行。下面的作业生成带孔圆台，并写入实际网格。

```json
{
  "solids": [{
    "id": "collar",
    "rgb": [172, 137, 86],
    "max_error_pm": 867,
    "shape": {
      "type": "frustum",
      "radius_nm": 6000000,
      "top_radius_nm": 4500000,
      "height_nm": 3000000,
      "wall_nm": 800000,
      "segments": 96
    }
  }],
  "save": "collar.nm.json"
}
```

`max_error_pm` 是必填的逐点欧氏距离上限，单位皮米。零意味着计算出的点必须已经落在纳米格上。每轴就近取整，正负中点均向远离零的方向舍入，三轴合计的舍入距离至多为 500√3 皮米。程序用任意精度整数比较距离平方，越界、不同顶点合并、面塌陷或翻转均拒绝。这个界限只描述采样点的存储误差。曲面离散误差由分段数或曲面容差单独控制。

| shape.type | 输入 |
|---|---|
| `frustum` | 以 Y 为轴，底半径、顶半径、高度和分段数如上。顶半径为零时得到锥尖。壁厚可省略 |
| `sphere` | `radius_nm`、`segments`、`rings` |
| `cylinder` | `radius_nm`、`height_nm`、`segments`，可选 `wall_nm`、`bevel_nm` 和实心件的 `socket_nm` |
| `prism` | `ring_nm` 按 XZ 平面逆时针给出简单轮廓，沿 Y 居中挤出 `height_nm`，可选 `bevel_nm` |
| `lathe` | `profile_nm` 为含 `r`、`y` 和可选 `fillet`、`spherical` 的母线点，另给 `segments`、`fillet_segments` |
| `parametric_surface` | `control_nm` 为矩形三维控制点网（外层 V、内层 U），`thickness_nm` 为正整数或同形正整数网格，`tolerance_nm` 为正整数。可选正整数权重网格 `weights`、`degree_u` 和 `degree_v`（各 1 至 7，默认 3）、完整整数节点向量 `knots_u` 和 `knots_v`。每轴控制点为次数加一至 64 个，节点规则与[参数曲面](PARAMETRIC.md)相同 |
| `ffd` | `source` 为嵌套形状，`displacements_nm` 按 Z、Y、X 排列三维位移，各向 2 至 8 点 |
| `heightfield` | `grid_nm` 含 `size`、`thickness`、`amplitude`、可选 `bend_radius`，以及整数 `samples` 或灰度 PNG 路径 `image` |

`bevel_nm` 需要 `radius` 和 `segments` 或 `tolerance` 之一。`socket_nm` 需要 `radius`、`depth` 和 `chamfer`，圆周分段数必须能被六整除。以上尺寸均为纳米整数。与既有 `mandrel-nm-1` 一致，文件保存拓扑、位置、部件标识和颜色。尚未承载旧工程的骨骼、材质图、切线或动画。
