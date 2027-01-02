# Mandrel 保真场景编辑与标定审阅

大网格可组合 `scope:"local"` 和 `primitives` 跨节点编辑圆角及交汇盘。`window.primitives` 给出源编号，`assembly` 给出外围装配检查。缺轨用 `recovery` 指定平面证据。角点传 `chord_tolerance_mm:0.01`，省略 `segments`，并授权相邻面重划。参见[可运行样件与实测](../acceptance/fillet/precision/results.md)。

已有网格用 [圆角识别与修复](FILLET_REPAIR.md)。`detect_fillet` 读取当前图元或选区，`analyze_fillet` 分开诊断几何和着色；解锁后可 `repair_fillet` 或在显式预算内 `rebuild_fillet`。这与单边 `mesh_edit.bevel` 的二次过渡不同。修订变化后重查 ID。`repair_fillet_auto` 请先 `preview_only:true`，再根据候选和预算决定是否提交。

完整命令列表以 `mandrel list_operations 0 256` 为准。`mandrel describe_schema move` 返回运动与变形参数。参阅[公开示例](AGENT_WORKFLOW.md)、[空间查询和变形](OPERATIONS.md)、[组合选区](../acceptance/universal/selection.md)、[属性编辑](ASSET_EDITING.md)、[操作栈](NONDESTRUCTIVE.md)、[多对象约束](CONSTRAINTS.md)及[可选修复](../acceptance/universal/repair.md)。原生 `finish_asset.profile` 显式选择[规则](QUALITY_PROFILES.md)并触发检测；不选且 `check_quality:false` 时不检查。

使用 open 打开 MGB、GLB、glTF、OBJ、MOBJ、STL 和 PLY。save 支持 MGB、GLB、glTF、OBJ、STL、PLY。外部格式先转换到可编辑 MGB，保存时查看 exchange 精度和损失报告。参见[格式矩阵](EXCHANGE.md)。

仅用于自己制作或有权编辑的资产。MGB 编辑保留原始容器，原生工程以 JSON 参数和操作日志为准。用 `mandrel skills` 查看操作指南。普通 `save`、`native_save` 和 `mandrel export` 均无需检测。按需执行 `mandrel check` 或 `mandrel check-alignment`，检测结论不影响普通保存。

## 单图红线与灰模

只需建模时，取 [示例](../acceptance/single-view.json) 前五条命令，在末尾加 `{"op":"save","path":"model.mgb"}` 即可。需要对齐检测时另行冻结参考清单，在相同工作目录运行 `mandrel check-alignment expected.json model.mgb`。此命令只读，返回当次重算结果。MCP 使用 `check_alignment`，传 `{"contract":"expected.json","path":"model.mgb"}`。以下完整流程演示主动请求纠偏并生成配对验收报告。

求解失败时检查 `error.details.recovery`。恢复到同一冻结起点，按顺序重放 commands，逐步对照 revisions 后再继续。重放的结果为草稿，普通保存无需达到 0.5 px。

在仓库根目录运行 PowerShell 7。首条测试从解析多边形现场绘制 320 × 240 PNG。复放脚本读取这一张图，生成各自隔离的 CLI 任务和 MCP 请求。输入图片和模型均留在 `target/`。

```powershell
./acceptance/check.ps1
cargo build --release --locked --bin mandrel
./acceptance/replay.ps1 -Adapter warp
# 有 D3D11 物理设备时可另跑
./acceptance/replay.ps1 -Adapter hardware
```

最小 CLI 任务见 [single-view.json](../acceptance/single-view.json)。在只放有 `fixture.png` 的新目录中用 `mandrel studio job.json` 执行。复核同一成果时在该目录运行 `mandrel studio verify_artifact expected.json verified.mgb verification.json`。第三个文件可省略，此时只检查候选。接口返回本次重算的候选报告，只有 `save_verified` 最后提交的配对报告标记为已验收。

使用已加入 PATH 的工具在同一工作目录内运行以下示例，可分三批重放相同任务。各批在一个 MCP 进程中执行。CLI 和 MCP 分别使用空输出目录，禁止覆盖文件。

```powershell
$job=Get-Content job.json -Raw | ConvertFrom-Json
@(
    foreach ($i in 1,2,3) {
        $c=switch ($i) {1 {$job[0..5]} 2 {$job[6..9]} 3 {$job[10..12]}}
        @{jsonrpc='2.0';id=$i;method='tools/call';params=@{name='studio';arguments=@{commands=$c}}} |
            ConvertTo-Json -Depth 40 -Compress
    }
) | mandrel mcp
```

### 标注、建模与纠偏

1. 从空会话 `reference_open`，或先 `open` 自有 MGB、`native_open` 原生静态 JSON。使用已摆正、去畸变、已去 EXIF 的 RGB JPEG 或 RGB(A) PNG。原图左上角为零，像素中心为半整数。用 `image_coordinates` 将显示坐标映回原图。单次设备读回每维最多 4096，`review_overlay` 可分块超采样。
2. `camera_lock` 沿用下文相机。估计尺度设 `calibrated:false`，仅作草稿。已知姿态时可先 `camera_calibrate`，提供 `reference,camera,pairs`，其中 pairs 同下文 calibrate。把返回相机显式锁定。`project.world_mm` 是点数组，`unproject.points_px` 对应 `depth_mm` 或 `plane:[nx,ny,nz,d]`，平面满足 n·p=d。正交深度从目标平面向前方场景递增，透视从眼点算起。
3. `redline_draw` 传 `points_px`、同 ID 的线性 `svg` 路径文件或 `curve` 三选一。曲线有 `cubic.controls` 四点、`b_spline.controls` 均匀三次控制点和 `ellipse` 的 `center,radii,start_deg,sweep_deg`。圆弧取等半径。折线闭合时首点只写一次。`anchors` 为有序点下标。`redline_trace` 传粗折线与 `search_px` 1 至 128，沿各段法线估计局部梯度峰，交会相邻直线保留角点。检查 `confidence` 并手工修正，不能推定任意曲线或遮挡后边界。
4. `redline_edit` 传 `id` 与 `edit`。例如 `{"kind":"set","index":0,"point":[48.25,46.5]}`。可用 insert、remove、replace、reverse、close、split、merge、snap、offset、translate、scale、rotate、mirror、layer。曲线用 handle 改控制点，或显式 convert_to_polyline 后编辑离散点。`redline_query` 可写 `path,svg,overlay`，JSON 带修订、锁、图层与锚点，可在匹配的空参考图上 `redline_load`。编辑已锁线前要 `redline_unlock`，改线后重新锁定、绑定、冻结到新文件。
5. `blockout` 支持 extrude，传 outer、可选 holes 数组、thickness_mm 和相对目标面的 center_mm。正值远离相机。返回真实 key 和各环顶点映射。多件在修改网格前依次创建。已有 MGB 用 `bind_curve` 传 `id,key,vertices,back,thickness_mm,center_mm`，vertices 沿有序的前盖边，back 是对应背盖。前盖结构线只传 vertices。真实尺度、厚度和背面属于输入先验。
6. `modify_region.spec` 传 key 和 mode，支持 vertex、edge、loop、connected 的 vertices，face 的 faces，part、grow、shrink、invert、named，box、lasso、brush 的 points_px 和笔刷 radius_px。默认按可见顶点选，through 显式穿透。operation 可选 replace、add、subtract、intersect。name 保存或读取命名选区。可用 `preview.command` 试算编辑。move 增加 rotate、scale、offset 的 world/local/camera 空间，screen.delta_px、单点 pixel.point_px、normal.distance_mm、slide.towards 和 smooth.factor。
7. 约束示例为 `{"op":"constrain","id":"wall","rule":{"key":{"node":0,"primitive":0},"vertices":[0,4],"condition":{"kind":"length","mm":12},"tolerance":0.00001}}`。也可检查固定点、共面、对称、半径、平行、垂直、等距、同心、相切、体积和间隙。检查对象为世界毫米、立方毫米或单位方向残差。显式 `release_constraint` 后重冻。硬约束检查失败会回滚，不会自动调参消除冲突。
8. `freeze_contract` 在测量前锁住图像指纹、全场景范围、目标、受保护顶点、相机和设备。默认 warp 和 0.5 原图像素。用 `compare`、`silhouette_extract` 或 `error_regions` 重算，`budget` 仅在 compare 指定。align_step 和 align_until 共用示例 spec，可加 max_step_px。自动纠偏针对当前 region 及有序绑定，按 FLOAT 写回后重算。短弦缺自由度时 adaptive_refine 可拆分前后边与侧壁。单独拆边用 `{"op":"adaptive_refine","edge":[0,1],"t":0.5}`，需选中完整邻面扇。旧 rebuild 仍禁止切边界。
9. `review_overlay` 可加 `supersample:4`。红为目标，蓝为实际，紫为缺失。热图绿为上界合格，橙为超限或未决。灰模拼图依次是灰模、遮罩、归一化深度和部件 ID。报告中 max_lower_px、max_upper_px 为原图双向界，RMS、均值与 P95 只统计顶点。检查 missing、extra、violations、unresolved 与各曲线 leaves。若要求生成验收报告，在几何 pass 后使用 save_verified。普通 save 无需该步骤。只读复核不会继承报告里的成功字段。
10. `checkpoint/undo/redo` 包含标注和几何。新编辑会清空 redo。session_save 放在批次末尾，session_load 在相同工作目录重放日志，需要原始输入和已冻结清单。旧 fit 带文件输出，不能作为无副作用日志重放。失败时 CLI 非零，MCP 返回 isError。检查 details 内的最佳草稿、迭代和被拒原因。若保留了 PNG，重试时指定新路径。完整可执行示例由 [replay.ps1](../acceptance/replay.ps1) 写出，含 local、trace、manual、resume 和 mcp。

### 编辑命令与限制

以下片段可分别放入 CLI 数组或 MCP 的 `commands`。命令参数按当前几何编号填写。从单图示例的 blockout 之后开始，先试算再提交，随后恢复原状态。

```json
[
  {"op":"pick","pixel":[106,100],"through":true},
  {"op":"modify_region","spec":{"key":{"node":0,"primitive":0},"mode":"binding","name":"body.outer"}},
  {"op":"branch","name":"base"},
  {"op":"preview","command":{"op":"move","motion":{"kind":"screen","delta_px":[1,0]}}},
  {"op":"move","motion":{"kind":"screen","delta_px":[1,0]}},
  {"op":"version_diff","name":"base"},
  {"op":"checkout","name":"base"}
]
```

- `pick` 按深度返回面、最近顶点、世界点和重心坐标，支持 pose。face_loop 要求有序相邻面闭环。保存选区用 name。指定 binding 时 name 指红线 ID。用 `restore_region` 从命名版本恢复局部坐标。用 `{"op":"amend","index":6,"enabled":false}` 禁用从零计数的可重放操作，启用时可用 replace 换入完整命令。切换分支用 checkout。
- 标注支持 endpoint_snap、intersection_snap、前后相接的三次曲线 tangent 和 curvature_continuity。使用 `{"op":"redline_edit","id":"body.outer","edit":{"kind":"arc","segment":0,"sagitta_px":-0.75}}` 将一段弦改成指定有符号弓高的弧。检查 trace 返回的 review_segments 与 line.review_samples。图像真值证据见 [PHOTO_FIT](PHOTO_FIT.md)。
- `image_coordinates` 接收 points_px、inverse 和 mapping。示例 mapping 为 `{"crop_px":[30,1],"scale":[1.7,0.33],"dpi":144,"supersample":4,"center_px":[130,74],"radial":0.35}`。inverse 为 true 时从预览还原原图。非单调映射报错。该预览变换不对真实镜头做自动标定。
- `form` 接收 part、line 与 shape，使用锁定曲线。shape 可用 `{"method":"sweep","radius_mm":3,"segments":20,"fillet_mm":8}`、`{"method":"lathe","axis_px":120,"segments":32}`、`{"method":"loft","sections":[["end",18]],"segments":6,"steps":3}`、`{"method":"control_cage","levels":2,"thickness_mm":22}` 或 subdiv。生成后检查实际可见环再 bind_silhouette。任意控制笼和参数保留使用 [原生工程](HYBRID.md)。
- 用 `{"op":"mesh_edit","action":{"kind":"split_edge","edge":[1,2],"t":0.25,"seams":true}}` 拆开同一位置的各套缝边，保留各自 UV。操作按当前选区，支持 insert_vertex、add_face、delete_vertices、delete_edge、delete_faces、merge_vertices、merge_edges、merge_faces、weld、dissolve_vertex、dissolve_edge、dissolve_faces、insert_loop、cut、fill、grid_fill、bridge、solidify、array、extrude、inset、bevel、crease、subdivide、reduce、decimate、remesh、retriangulate、edge_slide、mirror。三角网的边由面定义。merge_faces 和 dissolve_faces 都会重新三角化。镜像需完整连通块。新侧壁及局部细分见下文。
- 局部笔刷用 `{"kind":"stroke","brush":"groove","seed":0,"radius_mm":8,"strength_mm":0.3}`。可选 draw、grab、inflate、clay、crease、smooth。沿网格边累积距离。inspect_defects 传 key。修复需显式策略，例如 `{"op":"repair","defect":"boundary","action":{"kind":"fill","ring":[3,2,1]}}`。修复会对照前后的缺陷数量。重复位置可能是属性缝，不能无条件焊接。详细参数与失败样例见 [工作区测试](../tests/workspace.rs)。
- 静态节点用 node_edit 的 node 和 action，支持 copy、rename、delete、reparent、isolate。默认只改选中的实例。要把单个实例的当前修改传给同一网格全部实例，使用 `{"op":"node_edit","node":0,"action":{"kind":"apply_shared"}}`。挂接维护世界变换。绑定、锁定、ID 压缩和动态依赖可能阻止操作。
- 对一般静态实体，在冻结前用 `{"op":"register_solid","budget":{"key":{"node":0,"primitive":0},"volume_mm3":[80000,82000],"depth_span_mm":[11.99,12.01],"max_displacement_mm":0.5}}` 登记每个实体。数值由项目给出。该路径冻结面拓扑，检查体积、深度、位移、投影覆盖和保序对应。要求投影单层。不能用来替代成对棱柱的增密验收。
- 单图 spec 可传 `rigid:[[0,1,2,3]]` 做屏幕平面刚体修正，或 `depth_mode:"fixed_plane",plane:[0,0,1,6]`，或 soft_weight 阻尼。参数求解用 `parameters:[{"pointer":"/parts/0/shape/size/0","range":[0.03,0.06],"probe":0.001}]`。联动部件先建立命名选区，再于冻结前用 `{"op":"solve_regions","names":["A","B"]}`。资源上限可指定 max_vertices、max_splits、time_budget_ms。检查 iterations 中存储后的坐标、约束与拒绝记录。超时在候选之间检查，无法中断设备调用。
- 分块诊断可在 review_overlay 增加 `"tile_px":512,"supersample":4,"zoom":"zoom.png"`。tile_px 是超采样后的边长，允许 32 到 4092，每通道最多 64 兆采样点。放大图用于目视定位，判定使用双向界。

详细的三态判定、适用形体与未完成项见 [验收记录](../acceptance/README.md)。下面的多视角拟合、普通保存和蒙皮审阅可独立使用。

### 局部表面建模

下列 `mesh_edit.action` 片段相互独立。先 `open`，用 `query` 核对面号、顶点号及方向；`region` 或 `modify_region` 选中图元内目标区域。选开放边时须明确解锁。先 `preview`，执行后读 `audit`、`transfer`、`changed_vertices`、`removed`，再用 `asset_fidelity` 检查 MGB 保存影响。涉及的距离和位移均为世界毫米，操作使用静态基础位置，不拟合动画中每一帧。不得跨图元、材质或实例自动拼接。

| action | 适用范围与拒绝条件 |
|---|---|
| `{"kind":"solidify","faces":[0,1],"thickness_mm":2}` | 完整、定向、开放的索引薄片。保留原面，沿顶点面积加权法线向内偏移，反转背面绕序、法线和切线手性并连接边界。正数是顶点位移，不是折角处的最小壁厚保证。拒绝局部截断、重合缝点或发生翻折的背面。 |
| `{"kind":"array","faces":[0,1],"count":3,"delta_mm":[100,0,0]}` | 按原始选面线性复制，保留共享角点及其当前属性。总数含原件，2–4096，至多新增一百万点。不是节点实例，不自动焊接。返回各份的首点和首面。 |
| `{"kind":"grid_fill","ring":[0,1,2,3,4,5,6,7],"span":2}` | 环方向按新面给出，不重复首点。偶数边长的单环拆为四段，列数为 span，行数为边数的一半减 span，均须为正。用四边曲线作双向插值，按行端点传递属性；拒绝折返网格。至多一百万格，结果为三角面，不恢复原四边形拓扑。 |
| `{"kind":"bridge","first":[0,1,2],"second":[3,4,5],"segments":2}` | 不相交的两个开放环，首点对齐，第一环沿新面方向，第二环相反。等点数时可指定 1–256 段直线插值，默认一段。不等点数时仅支持一段，按两环各自的边序比例推进，不优化扭转。 |
| `{"kind":"bevel","edge":[0,1],"width_mm":0.8,"segments":4}` | 一条非平坦、双侧流形内边。单段倒角或 2–64 段二次曲线过渡。宽度须小于半边长及两邻面高。不是多边交汇的圆角求解器。 |
| `{"kind":"subdivide","faces":[0,1]}` | 每个选面四分，邻面按共享边相容切分。`insert_loop` 与 `cut` 用 `normal,offset_mm` 切世界平面，不自动追踪四边面环。上述操作逐套拆分同位缝边，须选中完整邻面扇。 |
| `{"kind":"remesh","faces":[0,1],"max_edge_mm":10,"max_splits":256}` | 在指定面及其后代上反复切分长边，不移动原点。新增上限 1–1000000，包含缝边，超限回滚。返回迭代次数和最终补片最长边。不是体素重建或各向同性平滑。 |
| `{"kind":"decimate","faces":[0,1,2,3],"target_triangles":2,"max_error_mm":0}` | 在选中补片内消去互不相邻的内点。每次减两面，保护边界、厚度站、非位置属性差异及相对平均法线大于 30° 的折面。新旧面均朝向同一投影，误差上界取局部法向包围层厚度的最大值。达不到目标就报错；不是全局最优简化。单边指定收缩仍用 `reduce`。 |

`extrude` 沿平均方向挤出，`inset` 向所有选面顶点的均值按 `factor` 缩进，要求单环对中心可见，不是常宽偏置。两者和 `solidify` 在有 UV 时还必须传 `wall_uv`，例如 `[[0,0.75],[1,1]]`。使用者须保证该单位正方形内的矩形在每套 UV 中可用。按边分条，保留盖面 UV；不验证与原 UV 重叠，不重烘焙。带法线、切线或 UV 时侧壁分裂角点，`wall_charts` 给出范围，此时 `audit.boundary` 包括分裂缝，不宜只用索引边判断实体闭合。无法推导新侧壁的形变法线、切线增量时拒绝。裸网格不传 `wall_uv`。桥接和填孔沿用端点属性，UV 退化、手性冲突、权重槽不足或自交时不提交。面号以每步 `query` 为准。

定向用例见 [modeling_tools](../tests/modeling_tools.rs)：`cargo test --locked --test modeling_tools`。既有工具的矩阵和限制见 [workspace](../tests/workspace.rs)。

## 用原创技术夹具跑通 CLI 和 MCP

以下 PowerShell 7 命令在仓库根目录执行。测试动态生成带骨架、动画、形变、材质和共享网格的弧形薄片。实际使用时可直接指定自有 MGB 并先执行 `open` 和 `query`，依据返回的节点、图元、顶点、面编号选择区域。

```powershell
cargo test --locked --test studio fit_review_and_holdout -- --nocapture
$cli = Resolve-Path target/debug/mandrel.exe
$d = Get-ChildItem target/studio-curves-* -Directory | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$source = Join-Path $d.FullName arch.mgb
$out = Join-Path $d.FullName local.mgb
$job = Join-Path $d.FullName local.json
$key = @{node=0; primitive=0}
$ops = @(
    @{op='open'; path=$source}
    @{op='query'; key=$key; vertices=@(24,25,26); faces=@(16,17)}
    @{op='region'; key=$key; vertices=@(24,25,26); fixed=@(24,26); lock_boundary=$false}
    @{op='checkpoint'; name='selected'}
    @{op='move'; motion=@{kind='translate'; delta_mm=@(0,0,0.2)}}
    @{op='diff'}
    @{op='save'; path=$out}
)
ConvertTo-Json -InputObject $ops -Depth 12 | Set-Content $job -Encoding utf8NoBOM
& $cli studio $job
```

相同命令可分批送入一个常驻 `mandrel mcp` 进程。下例打开文件、修改、恢复检查点，并检查恢复后是否仍有改动。`tools/list` 可发现 `studio`，`commands` 为有序数组。CLI 的一次调用对应 MCP 的一批命令。

```powershell
function New-StudioCall($id, $commands) {
    @{jsonrpc='2.0'; id=$id; method='tools/call'; params=@{
        name='studio'; arguments=@{commands=$commands}
    }} | ConvertTo-Json -Depth 16 -Compress
}
@(
    New-StudioCall 1 $ops[0..3]
    New-StudioCall 2 $ops[4..5]
    New-StudioCall 3 @(@{op='undo'; name='selected'},@{op='diff'})
) | & $cli mcp
```

- 路径相对于进程工作目录。输出使用新文件名，已有文件会报错。`save` 只能位于最后。批次出错时会话回到批次开始时，之前写出的诊断 PNG 保留。无参数 `undo` 撤销一步，`undo.name` 恢复检查点。`open` 替换当前保真会话，普通工程的 MCP 会话独立。
- `query` 不带 key 时返回源目录，带 key 时返回当前修订的 `vertices` 和 `faces`。编号均为零起点，位置查询同时给出节点局部和世界毫米。`region` 重新指定唯一可编辑集，未选顶点及其他实例自动锁定。默认锁住开放边和与选区外相连的顶点。只对已明确列出的自由顶点使用 `lock_boundary:false`。`fixed` 指定额外固定点。
- `diff` 和 `save` 提供源/目标网格号、绑定路径、新旧 accessor、新 bufferView、相对 BIN 的偏移和元素宽度。`changed_elements` 是实际字节不同的元素索引。位置元素为顶点，索引元素为三角面内的单个角。可用 `bin_offset + element_bytes * i` 定位。源指纹随 `open` 返回。保留命令 JSON 即可对同一源文件重放。

## 布局与编辑边界

| 输入 | 操作与保证 |
|---|---|
| 合法 MGB 1 无修改 | 原文件字节直接复制，包括未知块。打开时检查容器，MGB 不适用 Khronos 校验。 |
| 内嵌 BIN 的稠密 FLOAT VEC3 POSITION，三角面，含交错步长 | 编辑后原 BIN 前缀保持不变，按被修改的属性追加紧密排列的数据和范围。共享 mesh 时仅改目标节点的 mesh 引用。源 accessor 和其他绑定保留。代价是每个改动属性追加一整条数组。 |
| 无索引三角面、无符号 8/16/32 位索引 | 均可改位置。有索引时可用 `{"op":"retopology","faces":{"0":[0,1,6],"1":[0,6,5]}}` 重排指定面。必须保留顶点集合、面数、定向边界和绕序。禁止跨锁区、重复面、退化和翻面。需要增删顶点时使用下文的 `rebuild`。 |
| 节点、层级、TRS、矩阵、颜色、UV、纹理、sampler、材质、skin、关节、逆绑定、动画、morph、其他扩展与 extras | 修改时 JSON 按值重新序列化，空白和键序可能改变。权重、形变增量、法线和切线原样保留。顶点变化也会平移对应的 morph 终点。拟合和未指定 pose 的审阅使用基础 POSITION 和静态节点矩阵。指定 pose 的审阅支持骨骼及 morph，不模拟材质透明度或扩展内部的特殊变形。外部 URI 不读取、不搬运，需保持相对解析位置。 |
| 被选中的稀疏、量化、扩展布局、Draco、meshopt、外部几何、GPU 批实例、非三角图元 | 可原样复制。读取这些几何时直接诊断。其他未编辑内容可保留。 |
| 仅有 .blend | 无直接读取入口。可从 OBJ 导入静态网格，骨骼和动画需要用 MGB 表达。 |

## 约束和多视角拟合

精确写入用 `{"op":"set_positions","world_mm":{"25":[0,-4,9],"42":[0,6,9]}}`。只改表内的顶点，出现锁点则整批回滚。可在同一次会话再次选择其他节点和图元。

`move` 在世界毫米空间求值。可加 `"weights":{"25":0.4}` 指定局部渐变，未列出的自由点权重 1。`region` 可加 `"thickness":[{"pair":[25,59],"range_mm":[19.9,20.1]}]` 限制点对距离，初始或修改后越界会失败。它约束指定截面的距离，不等价于全网格壁厚扫描。

| motion.kind | 其他字段 |
|---|---|
| translate | `delta_mm:[x,y,z]` |
| ray | `camera` 和 `distance_mm`，正值沿视线远离眼点，透视使用每点独立射线 |
| sections | `axis:[0,1,0]`，`stations:[[-10,[0,0,0]],[0,[0,0,1]],[10,[0,0,0]]]`。按世界坐标在轴上的投影线性插值，外侧延续端点值 |
| cage | `min_mm`、`max_mm`、`offsets_mm`。世界轴对齐控制笼包住选区，八角偏移以 x、y、z 从低位到高位排列，内部三线性插值 |

完整的三视图命令由上述测试生成在 `$d/job.json`。以下命令复用原始参考数据和两组截面边，输出新的拟合结果与四通道图。

```powershell
$fit = Get-Content (Join-Path $d.FullName job.json) -Raw | ConvertFrom-Json
foreach ($view in $fit[2].spec.views) {
    foreach ($field in 'baseline','overlay','heatmap') {
        $view.$field = Join-Path $d.FullName "$($view.name)-again-$field.png"
    }
}
$review = $fit[4].spec
$review.sheet = Join-Path $d.FullName again.png
$review.mask.overlay = Join-Path $d.FullName again-mask.png
$review.mask.heatmap = Join-Path $d.FullName again-heat.png
$fit[5].path = Join-Path $d.FullName again.mgb
$path = Join-Path $d.FullName again.json
ConvertTo-Json -InputObject $fit -Depth 24 | Set-Content $path -Encoding utf8NoBOM
& $cli studio $path
```

`{"op":"fit","spec":{"views":[...],"iterations":14,"tolerance_px":1,"require_rms_px":0.5,"rigid":[[25,42,59]]}}` 以选中的原始顶点链作观测。每个 rigid 组共享一个平移量，保持截面相对位置。重叠组或含锁点的组报错。`iterations:0` 只比较。下例给出一个视图，求解还需为各自由组提供独立训练角度。

```json
{
  "name":"front", "size":[200,128], "svg":"front.svg", "image":"reference.png",
  "camera":{"calibrated":true,"target_mm":[0,0,0],"principal_px":[100,64],
            "yaw_deg":0,"pitch_deg":0,"roll_deg":0,"lens":{"kind":"ortho","px_per_mm":1}},
  "curves":[{"id":"upper","vertices":[51,52,53,54]}],
  "holdout":false, "baseline":"before.png", "overlay":"after.png", "heatmap":"heat.png"
}
```

- 复用 `mandrel fit` 相机。Y 向上，正视从 +Z 看向目标，连续像素从左上计。透视镜头为 `{"kind":"perspective","distance_mm":400,"focal_px":400}`。已知方向、目标和相机距离时，可在 view 传 `"calibrate":[[[0,0,0],[100,64]],[[40,0,0],[140,64]],[[0,20,0],[100,44]]]`。至少三组独立已知世界点和像素，用最小二乘重估统一尺度或焦距、主点并报告残差。需提供合法初始镜头。单图无法自动确定真实尺寸、完整外参或遮挡部分。
- SVG 只读本地 svg/g/path。按 path ID 或只含一条路径的组 ID 选择。支持相对和绝对 M/L/H/V/Q/T/C/S/A/Z，单连续子路径，嵌套 transform 支持平移、缩放、旋转、错切和矩阵。以像素坐标标注，不接受 viewBox、CSS、脚本、外链。显式 stroke-dasharray 虚线权重 0.15，实线 1。PNG 支持 RGB/RGBA 8/16 位，JPEG 支持 RGB，按 RGB 解码，不使用 alpha。用 `{"id":"upper","vertices":[51,52,53],"threshold":0.5,"bottom":false}` 可代替 SVG，按列提取线性亮度达阈值的最上或最下像素。适用于连续亮前景。
- 每轮按最近线段对应点及投影雅可比求解加权位移。相机退化会报错。沿轮廓切线的滑移仍可能有多解。训练 RMS 上限可用 `require_rms_px` 强制，留出视图 `holdout:true` 只评分。前后报告按曲线双向采样，给出 RMS、中位数、最大误差、容差内比例、最差点和到参考的修正向量。红为参考，蓝为投影，热图由绿到红。这里衡量指定链，与自动可见性无关。
- `review.spec` 传 `keys` 数组、同格式相机、`size`、`adapter` 和新 `sheet` 路径。D3D11 输出透明底 2×2 素模、轮廓、近白远黑深度、部件 ID。ID 按 keys 顺序从 1 起，以 RGB 低字节在前编码。可选 `mask` 含 `image,threshold,tolerance_px,overlay,heatmap`。直接比较深度测试后的轮廓和同尺寸亮前景，报告 IoU、四邻域边界像素中心的双向最近距离及最差偏差。红为缺失，蓝为多出，灰为重合。预览要求透视下所有选中顶点位于相机前方。

## 原生制造、连接和正式审阅

用 [混合工程](HYBRID.md) 从零生成零件。`lathe.profile` 沿 Y 排列 `{r,y,fillet}` 的逆时针子午线，`loft.sections` 使用 `{y,size,radius,center,twist_deg}` 或截面 points。`cuts` 从 datum 进行孔槽加工，`anchors` 定义坐标架，`parent + attach` 跟随。`sweep.route` 用 `@part:anchor` 引用两端。下例在移动父件后重算路径，并通过 `checks` 的实际三角面距离和穿插检测验证配合。普通工程的地标标注仍用 `mandrel landmarks` 和 `mandrel fit`。

```powershell
cargo test --locked --test studio routed_socket_follows_parent -- --nocapture
$ports = Get-ChildItem target/studio-route-* -Directory | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$p = Join-Path $ports.FullName ports.json
& $cli inspect $p
& $cli render $p --adapter warp -o (Join-Path $ports.FullName cable.png)
```

Hermite 的可选 `sockets` 为两项 `{"insertion":0.006,"depth":0.008,"bore_radius":0.0021,"max_radial_gap":0.0002}`，单位米。圆截面沿端口法线反向插入直段，定长包含插入段。端口对准、最小弯曲半径、名义径向间隙及孔底余量见 route。声明的孔尺寸需与实际 cuts 一致，用 `checks` 单独验证实际间隙和干涉。改变父件后重新求值工程，不会自动沿任意动画重布线。
## 0.2.1 局部重建与动画审阅

在仓库根目录运行下列 PowerShell 7 示例。首次命令生成一个原创双关节薄片和另一个共享网格的实例。示例只编辑第一个实例，生成半程姿态素模并测量四个时刻的间隙。`studio` 既接受 CLI 命令文件，也接受 MCP 的 `commands` 数组。

```powershell
cargo test --locked --test studio rebuild_pose_review_and_collision -- --nocapture
$d = Get-ChildItem target/studio-motion-* -Directory | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$key = @{node=0; primitive=0}
$poses = @(0,0.25,0.5,1) | ForEach-Object { @{animation=0; time_s=$_} }
$camera = @{calibrated=$true; target_mm=@(0,0,0); principal_px=@(100,64); yaw_deg=0; pitch_deg=0; roll_deg=0; lens=@{kind='ortho'; px_per_mm=1}}
$commands = @(
    @{op='open'; path=(Join-Path $d.FullName animated.mgb)}
    @{op='region'; key=$key; vertices=@(6,7,11)}
    @{op='rebuild'; spec=@{faces=@(10); insert=@(@{face=10; barycentric=@(0.2,0.3,0.5)})}}
    @{op='query'; key=$key; vertices=@(25); pose=$poses[2]}
    @{op='review'; spec=@{keys=@($key); pose=$poses[2]; camera=$camera; size=@(200,128); adapter='warp'; sheet=(Join-Path $d.FullName half.png)}}
    @{op='collision'; spec=@{keys=@($key,@{node=1; primitive=0}); poses=$poses; clearance_mm=0.1; self_check=$true}}
    @{op='save'; path=(Join-Path $d.FullName example.mgb)}
)
$file = Join-Path $d.FullName example.json
ConvertTo-Json -InputObject $commands -Depth 20 | Set-Content $file -Encoding utf8NoBOM
& target/debug/mandrel.exe studio $file
```

### 编辑契约

- `rebuild.spec.faces` 选择当前面号，所有角点必须在 region 中。补片需为一个可沿平均法向无翻折投影的三角网格圆盘。内核在局部投影上执行约束 Delaunay 三角剖分，检查定向边界、退化、重复点、孤立点和与外部面的边冲突。只传 faces 可重新剖分。跨孔、闭壳或大折角应拆成多个局部操作。
- `insert` 中的 face 和 barycentric 按该面三个原始角的顺序定义新点。系数非负、和为 1，可在面内和补片内部共享边上插入。禁止切开边界边。新增点加入可编辑集，随后可用 `set_positions` 等命令移动。旧边界可以全锁定。
- `remove` 指定自由内点。删除前需选中整个邻接面扇，不得删除锁点、厚度端点或补片边界。示例夹具可从初始状态选 `vertices:[7,8,11,12,13,16,17]` 后执行 `{"op":"rebuild","spec":{"faces":[11,12,13,18,19,20],"remove":[12]}}`。可在一次重建中同时增删。
- 会话内顶点号稳定，新增号向后分配，删除号不可再选。`query` 返回活跃 count、removed 和 next_vertex。面号以每次返回的 rebuilt_faces 和 moved_faces 更新。MGB 的顶点数组必须连续，保存时只用活跃尾项填空。`diff/save.layouts[].vertex_remap` 给出会话号到文件号的变化，未列且未删的号保持原值。重新打开用文件号。源 BIN 和其他实例保留，因重排而变化的索引流、属性绑定和元素由 diff 声明。
- 新顶点按重心坐标插值位置、UV、颜色和每个 morph 的 POSITION/NORMAL/TANGENT **增量**。基础法线与切线方向重新单位化；有法线时将切线正交化，切线手性冲突拒绝跨缝插值。旧顶点继续使用原属性，不自动重算法线。下划线开头的自定义属性逐字节复制权重最大角点，并列取较小顶点号；这不是连续插值，严格保真模式可能拒绝。
- 按联合骨骼编号汇总 JOINTS_n/WEIGHTS_n 的贡献，按权重降序、编号升序确定性排序，保留源影响槽容量并归一化。`transfer[].discarded_weight` 报告超容量损失。整数权重跨组累计舍入，确保总和精确等于 255 或 65535。支持连续且各组格式一致的无符号 8/16 位骨骼号和 FLOAT 或归一化无符号 8/16 位权重。不推断新骨架。

### 姿态与碰撞

`open` 可查动画通道、采样器、关节和访问器。`query.pose`、`review.spec.pose`、`collision.spec.poses[]` 使用相同求值器。`{"time_s":0}` 表示默认节点、默认形变权重与蒙皮。`{"animation":0,"time_s":0.5}` 表示第一个片段的 0.5 秒。片段范围之外拒绝求值，短通道在自身有效区间外保持端值。支持 FLOAT 的 STEP、LINEAR 和 CUBICSPLINE，线性旋转用四元数球面插值。先施加局部 morph，再组合关节世界矩阵与逆绑定矩阵做线性混合蒙皮。`query.local_mm` 保持基础局部坐标，`world_mm` 返回姿态坐标。素模从变形面重建光照法线。取样不写回动画或节点。

`collision` 对每个采样时刻的全部指定部件对构建三角面 BVH，报告最近点、距离、穿插、闭合性和违规状态。接触、穿插、低于 clearance_mm 均算违规。只有索引边成对闭合的表面参与体积包含判断。`self_check:true` 检查单个图元内的自交并返回首个面号对，按共享索引识别邻接，分离索引的重合接缝可能被识别为接触。默认只报告。设置 `enforce:true` 会对违规批次返回 `pose_collision`、回滚会话并阻止末尾保存。仅检查指定时刻，不能证明帧间连续无碰撞。

### 定向实测

- 322,870 顶点的共享蒙皮网格拆分一个三角形，新增 1 点和 2 面。逐字节核对全部原始 POSITION、UV、颜色、关节、权重、morph 位置增量与其余 643,303 面的索引。删除用例将 25 点 32 面重建为 24 点 30 面，核对全部幸存属性和外部三角形的映射。
- 双关节夹具包含偏移逆绑定、父节点平移、子节点旋转和三次形变权重。新点权重为 179/255 与 76/255，形变增量 1.65 mm。0.25 s 与 0.5 s 的世界坐标通过独立公式断言。保存重开后的姿态坐标和碰撞报告一致。
- WARP 与 GeForce GTX 1050 Ti 两端实测首尾轮廓各变化 2,528 个像素。四个时刻的部件距离依次为 11.9534、8.8282、5.2462、0 mm。末帧穿插触发保存拦截。另用 STEP 驱动折叠夹具，0.8 s 无自交、1 s 检出自交。
- Khronos glTF Validator 复核原动画、拆面、删除、大网格增点及折叠五个 GLB，均为 0 错误、0 警告。另有未引用访问器或默认矩阵、空节点的信息提示。

## 0.2.0 定向验证记录

以下为本地原创技术夹具的实测，便于复现具体边界。`cargo test --locked --test studio -- --test-threads=1 --nocapture` 默认用 WARP。物理设备只需在新的 PowerShell 进程中设置 `$env:MANDREL_STUDIO_ADAPTER='hardware'` 并运行上面的 `fit_review_and_holdout`。CI 运行默认路径。所有输入、GLB 与 PNG 均在 `target/` 生成。

| 验证 | 本机结果 |
|---|---|
| 保真与锁区 | 322,870 顶点、643,304 面的共享蒙皮网格，选区含边界 954 点。精确比对 628 个位置变化，其他 322,242 个位置逐字节相等，原 BIN 整段保留，未编辑实例仍绑定源 mesh。空回写整文件相等。 |
| 拓扑与回滚 | 两个三角面换对角线，独立索引绑定。MCP 非法跨区重连时保留上次修订，恢复命名检查点后无差异。另覆盖点对厚度冲突、控制笼、截面插值、保投影移动和脚本拒绝。 |
| 曲线 | 两条截面链，正面和顶部联合训练，斜视透视相机只评分。前、顶、留出视图的双向 RMS 分别为 4.19603 → 0.00269、2.80425 → 0.00400、1.78615 → 0.00023 像素。来自解析曲线和已知相机，报告在 FLOAT 写回前计算。不能外推到真实照片或未知尺度。 |
| 设备与轮廓 | WARP 和 GeForce GTX 1050 Ti 的 D3D11 调试层均启用。各覆盖 6,400 像素。对独立向右平移 3 像素的参考遮罩测得 IoU 0.96319，最大偏差 3 像素，修正向量 [3, 0]。只对比语义像素和度量，未要求跨设备着色逐字节一致。 |
| 接头 | 父件平移 12 mm，两个端口的位置与法向残差均为 0。最小弯曲半径由 110.01 mm 变为 205.71 mm。孔壁到线缆三角面的最小间隔为 0.08202 至 0.08204 mm，满足 0.100 ± 0.025 mm 的装配检查。 |
| 交换格式 | 用本机 Khronos glTF Validator 2.0.0-dev.3.10 独立检查原件、位置编辑、曲线拟合、换边输出，各 0 错误、0 警告。每份另有默认矩阵与空节点两条信息。验证器只用于验收，运行时不调用外部建模或图片工具。 |

0.2.0 时的验证范围限于基础网格和指定装配姿态。未验证 JPEG 实拍标定、任意动画帧中的碰撞、通用曲面自交检测或真实角色动作。自有工程中的程序化几何、材质、动画创作与保真 GLB 的局部修改保持独立。

## 会话反馈与分组操作

原有 CLI 数组和未配置的 MCP 连接保持完整结果。MCP 的 `configure` 接受 `mode`（compact、detail、full）及 `transport`（both 或 structured）。调用一次空配置即启用 compact。structured 仅在客户端读取 structuredContent 时使用。完整技能可用 `skills` 获取，指定 `operation` 只查一个 MCP 工具。

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"configure","arguments":{"transport":"structured"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"studio","arguments":{"commands":[{"op":"preflight"}]},"_meta":{"mandrel":{"last":true,"since_rev":0}}}}
```

- `params._meta.mandrel` 可临时设置 mode。last 或 steps 选择最后一步或零起始下标。since_rev 要求当前修订匹配。写操作带正整数 sequence，连接内单调递增，重发相同序号只返回 duplicate_submission。序号在执行前消费，失败后纠正请求需要新序号。未带序号按用户主动再次编辑处理。批内参数可用 `{"$step":2,"pointer":"/id"}` 引用先前结果，操作名必须是字面量。日志记录解析后的值。
- `details` 输入 reference、pointer 和可选的 fields 字符串数组。数组指针支持 part_id、curve_id、offset、top_k（1–1024），按上界降序、ID 升序或原序返回 total、omitted、next。缓存单连接最多 32 条、16 MiB 序列化结果。超过单项上限直接返回完整对象。跨修订失效。详情是调用当时的快照，文件改动后应重新载入检查。
- CLI 也可传 `{"commands":[{"op":"preflight"}],"output":{"mode":"compact","last":true}}`。CLI 退出即结束会话，不颁发详情引用。保存命令必须位于末步。精简输出不改变磁盘证据。
- `preflight` 报告静态认证阻碍。能编辑和普通保存不代表能认证。内嵌 PNG 的不透明实体可按原几何范围复核，冻结图像内容、材质槽、UV 流和纹理引用。透明层、扩展、蒙皮、动画、morph 和外部纹理没有静态证明。多层投影仍需完整可见性证明。未知比例和背面不能作实测尺寸。
- `analyze_reference` 接受 id、image、可选 camera 和同尺寸亮前景 mask。按遮罩、alpha 或边界主色估计像素格轮廓、孔、调色板和垂直镜像重合率。斜对角接触会请求明确遮罩。结果不自动锁定。使用 redline_draw、redline_lock 确认后，`build_from_reference` 传 outer、thickness_mm 和可选 holes 生成绑定挤出，或给 shape 执行 form。其他形状需另行绑定。
- `fit_auto` 在冻结全场景上使用 budget（1–1000 轮）、可选 max_step_px、target_rms_px 或原生 parameters。未提供参数时使用当前绑定选区和按残差细分。命名选区用 `refine_region` 的 name、budget、max_step_px，保留固定点与厚度，不跨入联合选区。低层 align_until 和 align_step 只有显式 `optimize_rms:true` 才在几何通过后继续。rms_status 为 met、unmet、inconclusive 或 not_requested。失败回滚后在原起点执行 `error.details.recovery.resume`，起点、原图与逐轮指纹必须一致。
- `repair_auto` 输入 defect 和 1–32 个允许的候选 mesh_edit 动作 candidates。每个在隔离副本试修，要求缺陷清零且其余已检测缺陷不增加。多解或无解不提交。仍需用户提供允许动作和属性先验。
- `material_from_reference` 接受 region_px（x、y、宽、高），可指定 0–1 的 roughness 和 metallic。返回用于同一工作目录的可编辑材质图。区域均色用于补全，投影覆盖完整原图。未估计法线。 `review_auto` 需要 adapter、size（64–4096）、已有 directory，可给 focus 图元键。输出整体、侧后和可选局部灰模诊断图。已有同名文件会报错。
- `finish_asset` 输入 path 保存当前载体，require_textures 要求有已分配的内嵌贴图。contract 与 report 必须同时提供才执行 save_verified。从 native_open 导出 MGB 或 MOBJ 可在 finish_asset 指定 bake 适配器、check_quality、require_textures 或 without_maps。缺失的必需贴图会阻止写出，without_maps 与请求烘焙或必需贴图互斥。转换格式不能继承原生认证。烘焙目录与显式审阅图像是单独的文件输出，批次失败时仅会话与分阶段保存回滚。认证 verified 范围仅为几何投影及 D3D 采样一致性。请另读 model_to_image、redline_to_image、quality_status 和 reload_status。

版本变更后重新冻结并复核，旧版报告不能沿用。完整分块回读指纹采用四个行序 RGBA 平面哈希按小端拼接后再哈希，单块原始指纹保存在 tiles 中。显式 sheet 才分配整幅多通道拼图。

## 补充工作流和边界

0.5.0 的 Studio 预览用 Direct3D 11 整数计算着色器处理深度、透视法线、光照和部件 ID。覆盖按全局像素中心及左上填充约定计算，支持分块回读和逐像素复核。冻结合同、红线文件与表面路径文件内的定点坐标和权重按有符号整数分子保存，除以 2¹²⁸ 得到对应单位的值。旧版本文件须从原任务重新生成。交互查询仍返回原单位。

Studio 的二进制场景格式见 [MGB](../acceptance/mgb.md)。交互 JSON 仍可使用十进制输入。独立整数入口见 [整数管线](INTEGER.md)。

- `estimate_camera` 接收 `principal_px` 和 `families`。每个方向族是一组 `[[x0,y0],[x1,y1]]` 线段。提供两至三个正交方向族。线性退化不返回可用焦距。参考分析增加多尺度结构线。单图无深度先验时保留歧义。
- `build_from_reference` 可指定 `alternatives` 比较候选投影。和直接给定的形状、厚度或孔互斥。`fit_auto` 对指定原生参数作联合求解。保留连续误差上限与硬约束。它不会自动推断所有允许编辑的参数。
- `repair_auto` 在显式 `candidates` 和 `policy` 间二选一。后者可选 `orient`、`weld`、`normalize_weights`、`remove_duplicate_faces`、`fill` 加 `max_perimeter_mm`、`extend_uv` 加 `set`、`relax` 加 `max_displacement_mm`、`separate` 加 `direction`、`clearance_mm` 和 `max_displacement_mm`。只处理所选区域和可识别的缺陷。无法唯一确定动作时返回歧义。
- `path_bind` 需要 `id`、`transfer_mm` 和 `sites`。每个站点给出 `key` 及 `kind`。顶点用 `vertex`，边用 `edge` 和 `t`，面用 `face` 和 `barycentric`。`path_query` 可选 `pose`。在保存模型前运行 `path_save`，重新打开匹配的资产后用 `path_load` 加载同一旁文件。
- `freeze_contract` 可指定 `pose` 的动画索引 `animation` 与 `time_s`。该姿态的复核仅适用于对应原文件和时刻。不能推及整段动画。多层透明材质仍不能认证。
- `review_auto` 在原始视图外另写编号联系表。已有原图及相机时，`review_crop` 以 `region_px` 的左上角 X、Y、宽和高生成原图与灰模对照，另传 `path` 和 `adapter`。不替换正式验收图。

## 0.5.5 独立蓝线

在空输出目录中使用 320×240 的 fixture.png。定向测试 reverse_lines 动态生成这张图及工件。CLI 执行 `mandrel studio <仓库>/acceptance/reverse.json`，MCP 用另一个含同图的新目录，在 PowerShell 执行 `Get-Content <仓库>/acceptance/reverse-mcp.jsonl | mandrel mcp`。两者均由 Studio 处理命令数组。输出路径必须未占用。

- 在 open、native_open 后设置 reference_open、camera_lock，或在 blockout、form、move 后直接执行 `{"op":"redline_reverse","source":"geometry","reference":"front","path":"blue.json","svg":"blue.svg","overlay":"blue.png"}`。无须绑定或冻结。按相邻面朝向与二面角选择轮廓和折边，默认 crease_deg 为 35，允许大于 0 小于 180。全场裁剪保留面、边、交界标记和每段可见区间。孔按闭环方向识别。原点在左上，像素中心为半整数。使用 pose 时在加载、比较与投射时提供同一姿态。
- `source:"clay"` 使用 hardware。supersample 可选 1、2、4、8，tile_px 为 32 至 4092。独立 D3D11 灰模按全图坐标拼合覆盖和 ID，几何决定遮挡和折边，近轮廓用 ID 跳变定位。纯亮度轨迹标为低置信 shading 候选，不参与默认匹配。clay 参数另存干净灰模。提线阶段不读取参考图颜色、已画红线或对齐报告。
- `{"op":"redline_reverse","reference":"front","source":"manual","model_lines":"blue.json","adapter":"hardware","path":"edited.json","overlay":"edited.png","edits":[{"kind":"draw","id":"rib","key":{"node":0,"primitive":0},"role":"seam","points_px":[[80,92],[131,97]],"closed":false},{"kind":"replace","id":"rib","start":0,"end":1,"points_px":[[82,95]]},{"kind":"undo"}]}`。省略 model_lines 从空稿开始。replace 使用左闭右开下标，remove 传 id。每次另存，automatic 保留自动稿，history 保留撤销栈。模型、相机、画幅、姿态与版本必须匹配。
- `{"op":"redline_compare","reference":"front","model_lines":"edited.json","limit_px":0.5,"report":"diff.json","overlay":"diff.png","heatmap":"heat.png"}`。锁定红线参与匹配。按部件名、角色、开闭性、方向与投影重叠确定候选，法向搜索限 16 px，方向余弦至少 0.94，近似等分候选列为歧义。只裁掉可证实与被遮挡模型片段重合的红线区间。断段保留各自来源。红、蓝、绿、紫、橙分别标注参考、模型、容差内重合、缺失、多余。热图从绿到红，在 limit_px 饱和。量纲是原图像素。连续界只针对折线集合。按弧长每段等分至步长不超过 1 px，区间中点加权计算 P95、RMS 和限内覆盖率。blue_to_red 的 correction_px 指向参考，反方向字段指向蓝线。证据不足或界跨限为 inconclusive。光栅定位估计不提供精度保证。
- 显式传入 `"correction":{"op":"move","motion":{"kind":"translate","delta_mm":[-2,0,0]}},"redrawn":"next.json"`，仅预演并尝试当前选区一次，或传已满足原冻结条件的 align_step。每步重新提线，保留严格改善，约束失败时整批回滚。独立诊断不授予认证，原有 save、native_save、compare、review_overlay、check-alignment 和 save_verified 各有独立契约。

### 从线到表面

`{"op":"path_project","id":"trim","reference":"front","line":"rib","model_lines":"edited.json","confirmed":true,"key":{"node":0,"primitive":0},"transfer_mm":0.02}`。不传 model_lines 时选择已锁红线。沿投影线与三角形的相交区间计算透视正确的重心权重。未命中、前景遮挡、其他部件、等深和断开均分段，后续段为 trim.1 等，查看 gaps。使用 path_query 检查世界毫米坐标，MGB 用 path_save 和 path_load 传递，拓扑变化沿用现有重映射。

`{"op":"path_material","id":"trim","radius_mm":1,"hardness":0.5,"path":"trim.json"}` 导出可直接放到 graph.nodes 下的 surface_stroke 节点。需相同部件名、局部位置、面顺序、变换和尺度。MGB 未提供原生材质图时，只生成节点与路径数据。详见 MATERIALS.md。

## 0.5.6 动态姿态与图案复核

在带动画的 MGB 上打开参考并锁定相机。向 redline_reverse、redline_compare、path_project 传相同的 pose，例如 `{"animation":0,"time_s":0.5}`。每个姿态独立提线。动画时刻、求值网格、相机或版本变化都会使旧文件失效。测试 `hardware_skeletal_pose` 使用原生挤出板件、两根骨骼、非原点逆绑定、混合权重、父节点平移和子节点旋转。测试目录中有 animated.mgb 与 poses.json，可在仅含原图和输入模型的空目录回放。

texture_review 可传 `"pattern_colors":{"base_color":{"background_rgb":[40,38,30],"ink_rgb":[40,198,205]}}`。支持从线性母版工程的内嵌贴图重载，例如 `{"op":"texture_review","reference":"front","adapter":"hardware","directory":"embedded","maps_from":"linear-4k.mgb"}`。图案方向、周期、误差和脚本见 [材质说明](MATERIALS.md)。CLI 数组也可直接作为 MCP studio 的 commands 值。
