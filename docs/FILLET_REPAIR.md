# 已有模型圆角识别、修复和重建

适用于有权编辑的 MGB 和 Studio `open` 可转换的三角网格。尺寸是世界 mm，角度是度，曲率是 1/mm，几何求解使用 Q127.128。只读检测不要求 GPU。写入需要**已解锁的索引三角网格选区**；其他节点或图元必须逐个明确授权。不要在原生参数工程的只读预览上改网格。

## 先运行示例

```powershell
mandrel capabilities
mandrel list_operations 0 256
mandrel describe_operation repair_fillet
mandrel describe_schema rebuild_fillet
mandrel studio acceptance/fillet/repair.json
mandrel studio acceptance/fillet/rejected.json
```

[成功样例](../acceptance/fillet/repair.json) 包含打开、选区、检测、分析、自动预演、保持拓扑修复、撤销、重建、严格保真检查。[失败样例](../acceptance/fillet/rejected.json) 用同一 R5 样件演示分段预算不足。两者不写文件。需要输出时在成功批次末尾加 `{"op":"save","path":"repaired.mgb"}`，路径不能覆盖已有文件。MCP 调用 `studio`，`arguments.commands` 是同一个命令数组；读取 `structuredContent.results`，在同一连接内继续操作。

### 只修原有顶点

从仓库根目录运行以下数组。实际资产先用 `query_asset_capabilities`、`query` 或 `selector_query` 确认编号，不要照搬样件的解锁范围。

```json
[
  {"op":"open","path":"acceptance/fillet/strip.mgb"},
  {"op":"region","key":{"node":0,"primitive":0},"vertices":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21],"lock_boundary":false},
  {"op":"detect_fillet","scope":"selection","include_damaged":true},
  {"op":"repair_fillet","fillet_id":{"$step":2,"pointer":"/fillets/0/fillet_id"},"radius_mode":"infer","distribution":"preserve_angle","continuity":"g1","preserve_topology":true,"max_displacement_mm":0.1,"radius_tolerance_mm":0.01,"tangent_tolerance_deg":0.5},
  {"op":"asset_fidelity","strict":true}
]
```

`$step` 从 0 开始。此样件只有一条圆角；任意模型应先检查 `status`、`fillets` 和 `ambiguity`，不要无条件取第 0 项。`fillet_id` 绑定会话修订、图元和有序截面。修改模型、改变选区或重放历史后重新检测。可显式传 `revision`。`preview`、`preview_operation` 和 `preview_only:true` 不提交几何；检查 `committed`，不能仅看进程退出码。一次提交对应一次 `undo` / `redo`。`session_save` 放在批次末尾，`session_load` 重放命令而不重写诊断图片。

## 特殊情形与大网格

### 接触轨损坏或完全缺失

用 `recovery:{}` 强制从保留的平面支撑分析；普通识别未命中时也会尝试从非平面选区恢复。`recovery.support_faces:[0,3]` 是两个不同平面上的种子面，不是顶点号。`fragment_faces` 必须完整列出允许替换的碎片，不能包含支撑种子。超过 64 个候选平面需缩小范围或显式给种子。系统按幸存弧样本、两侧退距和对应站恢复半径；没有足够证据时必须提供设计 `radius_mm`，不能把任意两块平面自动连起来。

`recovered_plane_plane` 仅允许恒定半径条带重建，不用投影、G2 或变径掩盖缺面。检测和执行要用相同的恢复提示。没有原始截面时着色或图像项标记 `absent_source_profile`。见[两条接触轨均缺失的可执行实例](../acceptance/fillet/extended/bridge.json)。

### 跨材质图元

主图元用 `region`；附加图元用 `primitives:[{"key":{"node":1,"primitive":0},"vertices":[...]}]` 列出允许编辑的源行。可以跨节点；每个 `(node,primitive)` 只能出现一次。主图元在前，其余按 key 排序。`primitive_ranges` 给出联合编号的 `first_vertex/first_face` 和数量；重建后看 `after.primitive_ranges`。固定点、特征点和恢复提示使用联合索引。预算按所有参与图元的实际变化合计，`changes.primitives` 给出明细。一次提交一起撤销。

[跨节点实例](../acceptance/fillet/precision/cross.json) 使用父子变换、镜像和非均匀缩放。在世界空间求解，按节点分别写回局部坐标、绕序和属性，未选共享实例保持原样。接缝比对只补偿原生位置编码经变换产生的量化差，不按弦高阈值焊接。`after.audit.max_seam_gap_mm` 给出匹配行之间的世界空间距离上界。几何接缝不合并 UV、关节、权重或 Morph；见[骨骼与变形样例](../acceptance/fillet/extended/joint.json)。检查针对当前静态几何，不保证动画中独立运动的节点仍相接。

### 跨材质角点和缺口

- [三材质角点](../acceptance/fillet/assembly/sphere.json)：`blend_corner` 选择所有相邻圆角及待替换盘。开放角点沿有向边缘延续各材质扇区；已有扇形盘按原材质分区替换。自动预演用 `repair_fillet_auto`、`allowed_strategies:["corner_blend"]`、`allow_topology_change:true` 和 `preview_only:true`。
- [双材质缺口](../acceptance/fillet/assembly/corner.json)：`rebuild_fillet` 指定 `boundary` 的环序和 `boundary_width` 的首边段数。对边的材质分段必须对应，横边不能与之冲突。支持 `coons`、`hermite`、`bicubic`。
- 非扇形旧盘依照原三角形投影确定归属。投影折叠、接缝切过新三角形、内部材质消失或源属性行不唯一时拒绝，不按面积投票。未列出的图元有共享顶点或边时，禁止单侧移动、删除或拆边。
- `action.material_partition` 给出 `method`、`geometric_samples`、`seam_copies` 和逐图元变化。预算按实际属性行计算，包括接缝副本；角点几何指标看 `after.corner`，不要用一条入射带的半径误差代替整个角点的误差。

### 自适应角点：0.01 mm

传 `"chord_tolerance_mm":0.01`，省略 `segments`，用 `max_segments` 设上限。允许替换与边界共边的相邻面，明确给出 `budget.max_removed_faces`，否则无法拆分旧边。超差三角形在目标曲面上增加采样，接缝两侧分别传递属性；旧端点不移动。`adaptive_edge_splits` 是总剖分数，`rim_splits` 是其中的边界剖分，`retriangulated_neighbours` 是同步替换的邻面数。`changes` 包含补片和受影响邻面，`after.corner.chord_error_mm` 仅针对角点补片。

`chord_measure` 区分球面三角形极值 `spherical_triangle_extremum`、Coons 与双三次曲面的保守界 `bernstein_bound`、Hermite 和非多项式过渡的边与内部采样 `edge_and_interior_samples`。采样值不等于连续曲面的全域上界。锁定粗 `segments`、预算不足、未授权邻面或量化后超差将拒绝提交；不自动降低精度。见[同一粗球角修复](../acceptance/fillet/precision/sphere.json)、[双材质 Hermite](../acceptance/fillet/precision/corner.json)与[重载测量](../acceptance/fillet/precision/results.md)。

### 连通大网格的局部窗口

先选完整圆角及支撑邻域，使用 `{"op":"detect_fillet","scope":"local","local_margin_mm":1}`，后续命令沿用相同 `scope`、余量和 `primitives`。所有参与图元共用同一空间窗口，纳入与选区关联面包围盒及余量相交的三角形包围盒、各自的 UV 重叠候选。初次仍需扫描源数据。缓存绑定会话修订、图元和授权范围；改变映射后重新检测。余量默认 0，合计最多 65,536 面、196,608 点；超出范围时报 `fillet_window_conflict` 或 `fillet_budget_exceeded`。

**输入**：`region` 和 `primitives[].vertices` 是各图元原始行号。`boundary`、`corner_faces`、固定点、特征点、恢复提示使用联合源编号，按主图元在前、附加图元按 key 排序累加源行数或面数。

**输出**：单图元映射 `w = window`，联合映射 `w = window.primitives[k]`。先按 `primitive_ranges[k]`（重建后 `after.primitive_ranges[k]`）减去窗口联合偏移，得到该图元的窗口内编号 `i`。原始行号是 `w.source_vertices[i]`，新增行号是 `w.new_vertices_start + i − w.source_vertices.length`，面号按 `w.source_faces[i]` 或 `w.output_faces[i]`。若需转回联合源编号，加 `w.first_source_vertex` 或 `w.first_source_face`。

**装配**：局部预演与提交都对回写后的几何做外围碰撞检查。指定 `min_clearance_mm` 时，在 `assembly` 中查看 `before_clearance_mm`、`clearance_mm` 和 `narrow_phase_pairs`。距离为空不代表 0；无外围图元时不能要求局部装配间隙。未授权的实例不会获得写权限。窗口统计不证明整体厚度或体积；`min_wall_mm` 和体积预算仍需 `selection`。重建要写回完整索引流，近邻碰撞或精确间隙查询可能需要完整参与面。见[实测成本](../acceptance/fillet/assembly/results.md)。

### 曲面支撑的 G2

`continuity:"g2"` 以实测接触和支撑弦拟合每站的有符号密切圆；横向半径变化使用两侧各自的法曲率，纵向使用按实际站距参数化的五次 Hermite 放样，包括周期接缝。拟合支撑和过渡共享位置、一阶及二阶边界数据。查看 `continuity.g2_error_per_mm` 和 G2 报告中的横向、混合、纵向误差、支撑拟合残差及正则性采样。不能与严格恒定半径同时指定。缺少可靠的支撑样本、矛盾的接触弦、折返或奇异参数化返回 `fillet_curvature_conflict`。这是相对拟合曲面的连续性，不是未知源 CAD 的全局保证。

## 选操作

| 操作 | 使用条件和返回 |
|---|---|
| `detect_fillet` | 按 `key` 或当前选区识别支撑面之间的截面条带。返回 `fillets[]`、`junctions`、`revision`。`scope:primitive` 看整个图元，`selection` 过滤与选区相交的带，不是截断几何。`include_convex/concave/damaged` 默认包含。 |
| `analyze_fillet` | 同检测，附 `geometry` 及 `shading`，分别列出每个站和顶点的几何、法线误差及支撑接触。 |
| `analyze_curvature` | 不要求先找到圆角。按点列出邻接、离散主曲率和方向、平均及高斯曲率、二面角、曲率变化率、采样密度、对向射线厚度。开放、孤立、退化或非流形的缺失量不能当成 0。 |
| `repair_fillet` | 轻度凹陷、鼓包或采样不匀。保持索引和行号，只改获准位置及已有法线/切线。只修着色用 `strategy:normals_only`，没有 NORMAL 时拒绝。 |
| `refit_fillet` | 用 `fit` 约束截面；省略时使用两侧相切与联合半径。受支撑面和位移限制。 |
| `rebuild_fillet` | 对可恢复条带用 `method:rolling_ball`，可替换缺面、重叠碎面或不足的横向采样。指定四边界缺口可用 `coons`、`hermite`、`bicubic`。 |
| `replace_fillet` | 必须传 `radius_mm`。沿支撑面移动切线，按预算重建；不自动缩小半径。 |
| `remove_fillet` | 将可恢复的带替换为支撑交线及两侧面，不再计算圆弧误差。不要传 `radius_mm` 或 `method`。 |
| `blend_corner` | 选择所有相邻条带及可替换角点面。联合匹配末端截面，不串行倒角。`auto`、`rolling_ball`、`sphere`、`setback`、`multi_boundary` 或四边界方法。 |
| `variable_fillet` | 必须提供 `radius_profile`；使用球族包络条件，不把旧截面直接等比缩放。沿已有纵向站求解。 |
| `repair_fillet_auto` | 在隔离修订中分别试算允许的策略。失败原因见 `candidates[].error`；相同分数而编码结果不同、不唯一或无可行解时不提交。 |

## 拟合和设计约束

- `detection_tolerance_mm` 默认 0.01。图遍历在重合位置上分析几何连接，不合并 UV、材质或硬边行。按支撑变化、切线、截面一致性估计半径与置信度；`sections` 给出顶点、轴向、接触点、切线与切平面理论交线上的点。`damaged_regions` 为超差顶点，`broken_edges` 标记截面连接异常。置信度是几何证据评分，不是概率。
- `fit.method`: `three_point` 取首、中、末；`least_squares` 最小化径向残差；`robust` 用 `outlier_mm` 限制异常样本的权重；`endpoints` 固定两端；`tangents` 求支撑偏移交点。`centers_mm` 每站一个三维中心，投影到站平面。`weights` 为每个截面等长的正数数组。`joint_radius:true` 取各站拟合半径中位数后共用半径重算。`iterations` 为 1–64，默认 32；`convergence_mm` 默认 1e−9。无独立样本或迭代未收敛即拒绝。
- `radius_mode:infer` 沿用检测结果；`constant` 无显式尺寸时使用共同半径；`fixed` 配 `radius_mm`；`profile` 配控制站。局部支撑用接触切平面或截面密切圆近似，非全局 CAD 距离场。过短支撑、偏移过曲率中心、反转或干涉均可能拒绝。
- `distribution` 可选 `preserve_angle`、`uniform_angle`、`uniform_arc`、`adaptive`、`preserve_features`。`fixed_vertices` 保护位置；`feature_vertices` 保护采样特征。顶层 `weights` 的 `radius/tangent/curvature/displacement/spacing` 为无量纲角度优化权重，区别于 `fit.weights`。硬约束优先。
- `segments` 显式指定横向段数；`min_segments/max_segments` 限制范围。无显式段数的圆弧重建默认弦高 0.01 mm、最多 4096 段，单次生成有 100 万采样点上限。圆弧步长由 `2 acos(1−ε/R)` 和 `normal_tolerance_deg` 等共同限制。原拓扑不足不会隐式增段。`max_edge_mm`、`max_aspect_ratio` 还会检查写入的三角形；纵向站过疏不能靠增加横向段数解决。
- `continuity:g0/g1/g2`。设计接触误差上限 0.001 mm，半径默认 0.01 mm，相切默认 0.5°。G1 不保证三角面法线夹角也为零。平面与圆弧的曲率跳变通常为 `1/R`。G2 使用横向曲率渐变，返回 `analytic.max_deviation_from_circle_mm`，不能与严格固定半径同时要求。只对可确认的支撑方向报告曲率连续，非任意曲面的全局 G2 证书。
- `normal_mode` 可用 `analytic`、`cylinder`、`sphere`、`fitted`、`area` 或 `angle`。保持切线手性，重新正交化；不能无损改写的 Morph 法线或切线冲突会拒绝。几何正确时独立执行 `{"op":"repair_fillet","strategy":"normals_only","normal_mode":"analytic"}`。

### 变径和交汇

以下是已有匹配选区上的单条命令。`t` 按中心轨迹归一化距离从 0 到 1 严格递增。`linear` 的斜率突变只允许 G0；`monotone_cubic` 用单调插值；`hermite` 允许站点 `derivative`（mm/归一化距离）。`lock_endpoints:true` 要求首末半径与原始值相符。闭环需匹配接缝，控制极值间缺少可用站则拒绝。

```json
{"op":"variable_fillet","radius_profile":[{"t":0,"radius_mm":5},{"t":0.5,"radius_mm":4.5},{"t":1,"radius_mm":5}],"interpolation":"monotone_cubic","distribution":"uniform_angle","max_displacement_mm":1,"preview_only":true}
```

角点可指定 `corner_faces` 和按边界顺序、不重复起点的 `boundary`。四边补片从第一角开始，`boundary_width` 是第一边的分段数，两对对边的分段数须分别相同。共同球心与半径成立时可选球面；异径退距需要足够的支撑长度。交汇求解依赖可识别的末端截面与唯一边界盘，不能仅给一个角点坐标。角点自身的测量在 `after.corner` 和 `action`，不是相邻带的径向误差。

## 事务、预算和结果

`budget` 与 `heal_mesh` 一样按实际新增及移除的行、面分开计算，不以净增量代替。`max_added_vertices/max_removed_vertices/max_added_faces/max_removed_faces/max_displacement_mm` 未给时为零。顶层和预算同时给出位移时取较小者。可加 `max_area_change_mm2`、`max_volume_change_mm3`，开放网格不能证明体积预算。`min_wall_mm` 要求闭合且朝外，检查采样弦长；`min_clearance_mm` 检查其他图元。命名选区、厚度约束、路径与装配约束仍有效。

`preserve_topology:true` 禁止换面。`preserve_uv/skin/morph:true` 保护已有相应行，不允许丢弃它们。变形拓扑和丢弃源属性行分别须显式 `allow_deforming_topology` 和 `allow_drop_attributes`；许可不等于姿态验收。UV、Morph、关节/权重按源边和重心坐标传递，不兼容接缝拒绝。保存前检查 `asset_fidelity` 和需要的动画姿态。

```json
{"op":"repair_fillet_auto","allowed_strategies":["normals_only","project_to_arc","project_to_cylinder","constrained_refit","adaptive_subdivide","local_rebuild","rolling_ball_rebuild"],"allow_topology_change":true,"max_displacement_mm":0.5,"radius_tolerance_mm":0.01,"chord_tolerance_mm":0.01,"budget":{"max_added_vertices":2000,"max_removed_vertices":500,"max_added_faces":4000,"max_removed_faces":1000},"preview_only":true}
```

可另选 `corner_blend`（多带时只授权该策略）或 `curvature_blend`（要求 G2）。先判定硬约束，再按响应 `score_order` 顺序比较；同分同编码视为同一结果。`status:no_feasible_candidate` 时查看各项错误；`fillet_ambiguous` 时缩小选区或重新指定证据。`after.audit` 是图元级，`after.mesh` 是带内统计。`radius_max_error_mm/radius_rms_mm` 是采样径向误差；`chord_error_mm` 是理想截面离散界；`discrete_chord_error_mm` 还考虑实际端点；`encoding_max_error_mm` 比较目标与 MGB 存储坐标。`attributes` 报告 UV 拉伸与新增行插值偏差。外部格式舍入和未测姿态不可由这些数值推断。

### 物理 GPU

在 `analyze_fillet` 或直接的修复命令中加入 `"visualization":{"directory":"已有空目录","adapter":"hardware","size":512}`。尺寸 128–2048。分析时指定单条带；联合角点修复按边界环取景，截面和热图只测首条入射带，灰色不是零误差。`local` 下出图对象是窗口。用 `preview_only:true` 可在不提交几何时输出对照，不能通过嵌套预览写文件。图像在批次成功后发布，撤销不删除它们。查看[条带](../acceptance/fillet/results.md)和[联合角点](../acceptance/fillet/assembly/results.md)。

### 失败和适用范围

- `fillet_not_found`、`fillet_support_missing`、`fillet_insufficient_samples`、`fillet_ambiguous`：检查是否同时包含两侧支撑与健康条带。普通圆柱本身不是圆角。未恢复出可配对的截面时不自行补形。
- `fillet_invalid_radius`、`fillet_radius_conflict`、`fillet_radius_too_large`、`fillet_offset_singularity`、`fillet_tangent_conflict`、`fillet_curvature_conflict`、`fillet_corner_unsolved`、`fillet_non_convergence`：检查给定尺寸、导数、切线、退距及固定点是否相容。
- `fillet_topology_invalid`、`fillet_self_intersection`、`fillet_attribute_conflict`：检查被保护边、重复或退化面、相邻实例和源属性。不要自动焊接或通过删面规避。
- `fillet_budget_exceeded`、`fillet_displacement_exceeded`、`fillet_precision_exceeded`：看 `error.details.evidence` 的实测量和 `min_required_segments`（可计算时）。`fillet_stale_revision` 必须重查，不能替换 ID 中的字符串。执行失败按 Studio 批次回滚。

缺轨恢复需要两片可区分的平面支撑、可追踪的边界和可确定的半径，不能从任意布尔碎面推断唯一设计意图。变径不增加纵向站，急变可能需要先重划分。厚度和曲面正则性检查有采样限制。未提供 `primitives` 时不会联合改写材质缝两侧。
