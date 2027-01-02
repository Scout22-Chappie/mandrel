# Mandrel 混合建模与交互会话

## 工程入口

[Studio](STUDIO.md#单图红线与灰模) 可直接 `native_open` 静态 JSON 工程。用 `native_edit.changes` 指定原文档中已存在的 JSON Pointer 和新值。编辑 `/templates/板名/0/shape/size/0` 会重新计算该模板的所有实例，改 `/instances/1/translate/0` 只移动第二个实例。工程尺寸以米计，Studio 顶点操作使用毫米。可同时修改材质图节点、分配、孔位和装配字段，整批重新求值失败则回滚。

`native_query` 返回可编辑文档。顶点和三角面编辑以 `indexed_patch` 写入 ops，含来源拓扑指纹、偏移、新点、删除表和可选三角面，支持 disabled。改变基础拓扑导致指纹不符时需重做相关补丁。用 `native_save` 在源文件旁另存 JSON，另存 `session_save` 以保留选区、标注和分支。自包含静态工程可用 `save_verified` 输出 JSON 和独立重载报告。带外部依赖、骨架或动作的工程不在此认证范围。像素报告不随再次导出转移。普通保存与导出无需单图或正式资产质量检测。

先决定数据所有权。修改已有 MGB 的局部顶点且需保留原始索引、实例、蒙皮和动画时用 [studio](STUDIO.md)。这里的 `shape.type=import` 用于把静态几何纳入工程重新加工和展开。两套会话可在同一个 MCP 进程中并存。

`mandrel inspect`、`bake`、`render`、`render-set`、`export` 接受 JSON 或 Rhai 主文件。执行路径为脚本展开、参数和模板绑定、装配及加工、局部编辑、布料和毛发、UV 与蒙皮。按需用 `mandrel check` 执行 `quality_gate.rs` 的独立检测。工程中的材质、贴图布局或外部网格改变后应重新烘焙。机械总成声明 `"grade":"production"`，人形声明 `"grade":"character"`。

默认长度单位为米，字段后缀 `_mm` 表示毫米。坐标为右手系，Y 向上，正视相机在 +Z 一侧。外部文件相对于工程目录解析。Rhai 生成的数据与声明式部件共用 ID 空间。操作按 `part_id` 在对应部件上顺序重放，作用于加工后的网格。装配及加工基准定义在编辑前的毛坯上。

## Rhai

以下内容可直接作为 `target/study.rhai` 运行。

```rhai
fn emit(i) {
    let r = 0.021 + 0.003 * noise(70,i);
    part(#{part_id:"ring."+i, material:"alloy",
          translate:[0.0, i.to_fixed()*0.009, 0.0],
          shape:#{type:"cylinder",radius:r,height:0.006,wall:0.003,
                  segments:48,bevel:#{radius:0.0004,segments:3}}});
}
for i in 0..3 { emit(i); }
#{materials:[#{id:"alloy",color:[163,158,149],metallic:0.85,roughness:0.32}]}
```

```powershell
mandrel inspect target/study.rhai
mandrel render target/study.rhai --view iso --size 1024 -o target/study.png
mandrel export target/study.rhai -o target/study.mgb
```

也可把 `{"type":"script","path":"forge.rhai"}` 或 `{"type":"script","code":"..."}` 放在 `parts` 或 `ops` 中。脚本可返回工程对象、部件数组，或调用 `part(map)`、`op(map)` 发出构造指令。使用同一份 shape、anchors、attach、cuts、subtract 和操作字段。脚本中返回的数组字段追加到工程，其他顶层字段相冲突将报错。需要定位几何错误时优先使用逐条发出方式，保留调用位置。直接返回对象后的内核错误以部件 ID 定位。

纯 Rust Rhai 关闭模块、时钟、eval、print、debug 和 hash。没有注册文件写入、进程或网络 API。数学函数使用弧度，旋转字段使用度。额外函数有 `noise(seed,index)`、`dot(a,b)`、`cross(a,b)`、`transform(cols16,point)` 和 `bezier(a,b,c,d,t)`。向量用三元素数组，矩阵按列排列。每段脚本最多 2,000,000 次操作、48 层调用、16,384 次发出。脚本仍可声明导入和灰度图文件，运行含外部依赖的工程前应审查这些路径。

## 新形状

所有示例字段均在 `parts[].shape` 内。

| type | 输入及约束 |
| --- | --- |
| `import` | `path` 指向 OBJ、MOBJ 或 MGB。MGB 可按节点索引 `node` 选择，默认读取所有带网格的节点并应用父子变换。只读静态几何，材质和绑定由工程提供。 |
| `control_cage` | `positions`、`faces`、`levels`。面为 `[chart_id,[v0,v1,...]]`，从外侧观察逆时针。每个标签形成单个 UV 圆盘。边 `crease:[[a,b,w]]` 与点 `vertex_crease:[[i,w]]` 的权重为 0 到 1。Catmull-Clark 细分 1 到 4 级。控制点上限为单笼 512、工程累计 1536。 |
| `bmesh_skeleton` | `nodes` 和 `levels`。首节点为根，每个节点有 `position`、正 `radius`、可选 XYZ 半径倍率 `eccentricity`。其余节点有指向先前节点的 `parent`。节点的 ±X、±Y、±Z 六个四边形端口按支路位移主轴分配，同一端口不可重复连接，节点截面之间须留出过渡距离。 |
| `heightfield` | `size:[width,height]`、`thickness`、`amplitude` 和二维 `samples[y][x]` 或 `image`。灰度 PNG 支持 8/16 位，最低一行对应 −Y。高度为样值乘振幅，背面在 −thickness。可用 `bend_radius` 绕 Y 轴贴合柱面。 |
| `voxel_field` | `origin_mm`、`cell_mm`、`edge_mm` 与三维 `samples[z][y][x]`。内部负、外部正，零面须完全包在采样盒内。目标边长与单元边长之比为 0.8 到 2。内核用三线性插值和解析梯度投影，执行边拆分、合并、翻转与松弛。 |

MOBJ 与 OBJ 接受顶点、纹理坐标、法线和多边形面，支持负索引。MOBJ 的坐标采用带 128 位小数的整数分子，详见[格式说明](../acceptance/mgb.md)。传统 OBJ 仅支持导入。MGB 要求 mandrel-binary-1、单个内嵌 BIN、TRIANGLES 和非稀疏 accessor。按同一节点内完全相同的位置焊接 UV 缝。破洞、非流形、退化、反向体积和自交会拒绝导入。默认切为圆盘并以 LSCM 展开。`uv:"preserve"` 保留合法的源 UV 布局作为一个图岛再打包，要求每个角有单位方形内的 UV，无退化或内部重叠。改变拓扑的操作会重新展开。

可在 `parts[].anchors` 添加 `"seat":{"triangle_index":3,"barycentric":[0.2,0.3,0.5]}`。位置与法线由毛坯三角面插值，后续按已有装配锚点使用。`sdf` 的 `mesh_sdf.shape` 可直接填入 `import` 形状，再参与平滑布尔。布料、植发和蒙皮通过部件 ID 引用生成的网格。

## stdio 与拾取

运行 `mandrel mcp`，每行一个 UTF-8 JSON-RPC 2.0 消息。stdout 仅承载协议，诊断走 stderr。一个进程维护一个会话。示例请求依次发送。

```jsonl
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"example","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"load","arguments":{"path":"target/scene.json"}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"render","arguments":{"args":["--view","front","--size","512","--pass","normal","-o","target/front.png"]}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"pick_pixel","arguments":{"args":["--view","front","--size","512"],"pixels":[[256,256],[1,1]]}}}
```

`new` 接收 `path` 和 `project` 工程对象，`load` 接收已有 JSON 路径。`checkpoint` 用 `name` 保存内存快照，`undo` 回退最后一条操作或恢复指定名称的快照。`save` 可在同一目录另存 JSON。导入文件和脚本仍是外部依赖。会话的 `inspect`、`bake`、`render`、`export` 共用 CLI 实现，`args` 传除命令与工程名之外的参数，包括输出路径和显式设备。对已烘焙资产编辑后，先重新 `bake` 再请求带贴图的渲染。检查 `result.isError` 和 `result.structuredContent`。

像素原点在左上，取像素中心。使用与渲染相同的相机及 `--only` 参数。射线与几何相交，不解析透明度或抗锯齿混合。批量结果在 `hits` 中，空处返回 `{"status":"miss"}`。命中含局部三角面索引、顶点索引、重心、世界及局部位置、世界法线、打包 UV、岛标签、最近角点和无符号离散平均曲率（1/m）。

`query_surface` 按 `kind` 区分以下请求。

- `ray` 使用世界坐标 `origin` 和 `direction`，可选 `part_id`。
- `closest` 使用部件 ID `a` 和 `b`，返回三角面表面的最近距离与有序点对。
- `section` 使用 `part_id` 与 `plane:[nx,ny,nz,d]`，平面满足 n·p = d，返回轮廓线段、环数、截面积与周长。
- `select` 使用 `part_id` 和 `select`，返回面、边、顶点及有序边界环 `loops`。原生选择器支持面索引数组 `faces`、与任一 `vertices` 顶点或 `edges:[[a,b],...]` 边相接的面、由种子面索引 `connected` 沿共边可达的整个区域、图岛 `tag`、`sphere:[center,radius]`、`bounds:[min,max]` 和 `cone:[axis,half_angle_deg]`。条件取交集，空间条件测试世界面心。`{}` 选择所有面。索引从 0 开始；上游改变拓扑时推荐用空间或法线条件重新选择。

## 操作日志

JSON 工程根字段 `ops` 是有序对象数组。用 MCP 交互时将 `type` 作为工具名，其余字段放进 `arguments`。失败时保留上一个通过校验的版本。自动回放会重新计算依赖项，耗时随工程复杂度与日志长度增长。选择索引对应上一步的拓扑，改变拓扑后应重新拾取。

```json
[
  {"type":"topo_edit","part_id":"shell","operator":"inset_faces","select":{"faces":[0]},"factor":0.25},
  {"type":"topo_edit","part_id":"shell","operator":"extrude_faces","select":{"faces":[0]},"distance":-0.001},
  {"type":"sculpt_stroke","part_id":"shell","brush":"carve","path":[[0,0,0.05],[0.01,0.02,0.05]],"radius":0.004,"strength":0.0008,"refine":true}
]
```

| operator | 参数与作用 |
| --- | --- |
| `inset_faces` | `select`、`factor`。以选区顶点均值为中心，按 1 − factor 缩放，沿边界建壁。 |
| `extrude_faces` | `select`、有符号 `distance`。默认沿局部面积加权面法线平移选区并闭合侧壁。可选 `direction:[x,y,z]` 归一化后指定世界方向，此时距离按世界米。 |
| `bevel_edges` | `edges:[[a,b]]`、`width`。非共面的二面角做局部倒角，两端在原顶点处收尾。 |
| `loop_cut` | 世界平面 `normal`、`offset`。成对拆分被穿过的边，在两侧面插入一致的截线。 |
| `bridge_loops` | `loops:[[...],[...]]`。两个等长、有序、无内部顶点的封口环，首环沿要移除的盖面绕向，次环以相反绕向逐点对应。 |
| `set_crease` | `edges`、`weight` 和 `levels`。以当前三角网格为笼，立即执行折痕细分。 |
| `split_edges` | `edges` 和可选 `factor`（默认 0.5，严格位于 0 与 1 之间），按给定端点顺序拆边，反向重复也拒绝。 |
| `subdivide` | `select`、`levels:1..5`。每级拆分选中面的边，邻面沿相同切点缝合。可按 `edge_length` 与 `curvature` 限制拆分。 |
| `quadrangulate` | `select`。每个选中三角形由边中点和中心分成三个四边形，网格和导出仍用每两个相邻三角面表示一个四边形。不是全局四边形流向优化。 |
| `smooth` / `relax` | `select`、`factor`（大于 0，至多 1）、`iterations:1..32`。前者向一环顶点均值平滑，后者只取切向步长并回投至操作开始时的最近表面。 |
| `remesh` | `select`、`edge_length`、`levels:1..5`，可选 `curvature`。先分裂长边，再做同级数的投射松弛。短边简化用独立 `decimate`。 |
| `decimate` | `select`、正整数 `count`（折叠边数）、正 `max_error`（米）。按短边优先在互不相邻的局部邻域折叠到原表面。检查端点位移、连接条件及面和 UV 朝向；单次无法安全完成指定数量时报告 `budget_exceeded` 并回滚。 |

### 0.6.2 局部细分和笔刷（implemented）

将以下完整工程保存为 `study.json`，运行 `mandrel inspect study.json` 或 `mandrel export study.json -o study.mgb --without-maps`。同一份 `ops` 可由 Studio `native_open` 读取；MCP 先 `load`，随后用 `sculpt_stroke` / `topo_edit` 逐条追加时不要再提供 `type`。`skills` 的 `operation` 指定工具名可查看输入 Schema。

```json
{
  "materials":[{"id":"earth","color":[154,102,71]}],
  "parts":[{"part_id":"form","material":"earth","shape":{"type":"sphere","radius":1,"segments":16,"rings":8}}],
  "ops":[
    {"type":"topo_edit","part_id":"form","operator":"subdivide","select":{"cone":[[0,0,1],40]},"levels":1,"edge_length":0.25,"curvature":0.6},
    {"type":"sculpt_stroke","part_id":"form","brush":"mask","path":[[0,0,1]],"strength":1,"radius":0.15,"falloff":"constant"},
    {"type":"sculpt_stroke","part_id":"form","brush":"draw","path":[[0.25,0,1],[0.35,0.12,1]],"radius":0.4,"strength":0.01,"pressure":[0.5,1],"direction":[0,0,1],"falloff":[1,0.7,0],"symmetry":["x"],"texture":[[0.5,1],[1,0.5]]}
  ]
}
```

笔刷沿世界坐标 Catmull-Rom 路径投影至最近表面，`path` 也可只含一个点。`radius` 是世界半径（米）。每段采样数为端点距离乘 5 除半径并向上取整，不接受零长度段。每个顶点使用最近的笔触样点，重叠样点不反复叠加强度。`select` 可把影响限制到选中面的顶点。带纸样坐标或 SDF 提取度量的结果网格请在上游编辑支撑体。

| brush | `strength` 与参数 |
| --- | --- |
| `draw`、`clay`、`inflate`、`deflate`、`carve`、`crease` | 米。分别为推挤、饱满堆积、膨胀、收缩、刻入、刻入并向笔触收拢。 |
| `grab`、`elastic` | 需要非零世界位移 `delta`（米），乘无量纲强度；弹性拖曳再按距离与拖曳方向衰减。 |
| `smooth`、`pinch` | 无量纲。余切拉普拉斯步长、向笔触轴线收缩的比例。 |
| `flatten`、`scrape` | 无量纲，绝对值不超过 1。前者移向采样切平面，后者仅处理平面正侧。`plane_offset` 沿轴偏移平面（米）；省略时 `scrape` 以笔刷内未完全遮挡的顶点平均高度为切削面。 |
| `twist` | 有符号度数，围绕采样处的轴旋转。 |
| `noise` | 米。由原笔刷空间位置与 `seed`（非负 64 位整数，默认 0）确定，坐标取整到半径的 1/4096。 |
| `mask` | 无量纲，绝对值不超过 1；正值叠加保护，负值擦除，结果截到 0..1。遮罩只影响同部件后续笔触及局部平滑、松弛、简化，不修改材质。 |

- `pressure` 为 0..1 标量（默认 1）或与路径等长的数组，分段线性插值。`direction` 是非零世界向量，覆盖笔刷方向及影响椭球的深度轴；默认按顶点法线，压平、刮削和扭转默认按采样表面法线。普通位移沿深度方向的支持距离为半径的一半。
- `falloff` 可用 `smooth`、`linear`、`sharp`、`constant` 或从中心到边缘均匀排列的 2..256 个权重，默认平滑，膨胀与收缩默认使用四次曲线。`texture` 为高宽各 2..256 的矩形权重数组，在笔刷切平面双线性插值，中心对应图像中心；所有权重均在 0..1。
- `radial:{"axis":[0,1,0],"count":4}` 含原笔触共 4 份（允许 2..64），先旋转，再按 `symmetry:["x","y","z"]` 所列不重复的世界坐标轴分别镜像并组合。共用世界 `center`，默认原点。位移、轴向和纹理跟随复制，反射会反转扭转手性；等距副本取平均。含所有副本至多 65,536 个样点。
- `refine:true` 细分一级，或用 `levels:1..5` 在笔触沿途细分多级；二者不同时提供。单独用 `refine:true` 沿用 0.6.1 的边中点距离小于 1.5 倍半径的判据。指定 `levels` 或 `edge_length` 时，每级选取包围盒与样点半径球相交的面。可选正 `edge_length`（世界米）使细分只处理超长边。可再指定 `curvature` 为 0..1；实际拆边阈值为 `edge_length / (1 + curvature × (1 − cos(二面法线夹角)))`。级数是迭代上限，不保证达到目标边长。一次局部细分结果不得超过 2,000,000 个三角面。
- 遮罩在操作日志中按顺序重算；新切点插值遮罩及各侧独立 UV。未提供遮罩转移的旧拓扑操作应放在画遮罩之前。`smooth` / `relax` 拓扑工具、`remesh` 的松弛和 `decimate` 保护选区边界、UV 间断、加工标签和法线夹角超过 `feature_angle_deg` 的特征线，默认 45°，允许大于 0 且不超过 180°。简化不折叠带遮罩的端点。若没有可修改的顶点则报错，候选结果不发布。

### 量测边界（partial）

`inspect.parts[].edit_metrics` 按 `op_index` 报告新局部拓扑操作、定向拉伸和笔触的变化：顶点/面数、是否改变拓扑、体积差、45° 特征边总长、UV 缝线总长、材质与 UV 转移方式。笔触还返回样点、副本、受影响和被遮罩的顶点数及最大笔刷位移。旧版加工指令不补造量测。这里的几何在原生绑定前求值，皮肤和 Morph 未验证；需要保留已绑定动画资产时使用 Studio 资产工作流。

`surface_vertex_sample_max_m` 是双向顶点到对侧三角面的最大采样距离，不代表全表面精确最大值。`surface_cover_bound_m` 在连接不变时使用对应顶点最大位移；改变拓扑后以采样值加两网格最长边，作为距离函数 1-Lipschitz 性给出的保守覆盖估计。`axis_support_error_m` 比较世界六个坐标方向支撑线，不是连续视图轮廓证书。使用 Q127.128，乘除和平方根按最近值取整，每次舍入误差至多半个最低位；量测不包含累计数值误差的区间证明。超范围、无有效作用、无效拓扑、翻面或自交均可使操作失败。按级重放、局部重网格和四边形构造不等于跨级细节层、全局引导线重拓扑或任意动画属性迁移。

## 验证与仓库边界

```powershell
cargo test --locked --test hybrid
cargo test --locked --test universal_sculpt
cargo test --locked --release --test hybrid
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

混合测试在 `target/hybrid` 动态生成夹具，使用真实子进程和 D3D11 WARP。旧版完整回归还需要本地历史模型库。模型工程、导出、贴图、比较图和审计文件保存在本地忽略目录，不提交。
