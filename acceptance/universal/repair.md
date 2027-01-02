# Studio 网格诊断与可选修复

范围：`partial`。适用于 Studio 打开的网格实例，修改要求索引三角形和匹配的活动选区。不是导入、普通保存、渲染或导出的强制条件。原来的 `inspect_defects`、`repair`、`repair_auto` 仍可用。

## 可执行示例

在空目录用 PowerShell 执行，`mandrel` 应在 PATH。两个同向三角形覆盖同一片开放曲面，意图是只删重复面，不封口。MCP `studio` 使用同一数组作为 `commands`。

```powershell
@'
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
f 2 3 1
'@ | Set-Content -Encoding ascii source.obj
@'
[
  {"op":"open","path":"source.obj"},
  {"op":"diagnose_mesh","key":{"node":0,"primitive":0}},
  {"op":"region","key":{"node":0,"primitive":0},"vertices":[0,1,2],"lock_boundary":false},
  {"op":"propose_repair","key":{"node":0,"primitive":0},"strategy":{"kind":"cleanup","remove":["duplicate_faces"]},"budget":{"max_removed_faces":1}},
  {"op":"preview","command":{"$step":3,"pointer":"/command"}},
  {"op":"heal_mesh","key":{"node":0,"primitive":0},"revision":{"$step":3,"pointer":"/command/revision"},"strategy":{"$step":3,"pointer":"/command/strategy"},"budget":{"$step":3,"pointer":"/command/budget"}},
  {"op":"undo"},
  {"op":"diagnose_mesh","key":{"node":0,"primitive":0}},
  {"op":"redo"},
  {"op":"diagnose_mesh","key":{"node":0,"primitive":0}},
  {"op":"session_save","path":"repair-session.json"}
]
'@ | Set-Content -Encoding ascii repair.json
mandrel studio repair.json
if ($LASTEXITCODE) { throw 'repair failed' }
'[ {"op":"session_load","path":"repair-session.json"}, {"op":"save","path":"edited.mgb"} ]' | Set-Content -Encoding ascii replay.json
mandrel studio replay.json
if ($LASTEXITCODE) { throw 'replay failed' }
'[ {"op":"open","path":"edited.mgb"}, {"op":"diagnose_mesh","key":{"node":0,"primitive":0}} ]' | Set-Content -Encoding ascii reload.json
mandrel studio reload.json
```

预期：第 1、7 步 `counts.duplicate_faces=1`；第 9 步及重载后 `faces=1`，边界仍开放。第 3 步的 `delta`、第 4 步的 `preview.delta` 和第 5 步的 `delta` 应一致。步骤按 0 起算。可将 `max_removed_faces` 改为 0 并在新的空目录重试，应返回 `repair_budget_exceeded`，不应留下该批次的新文件。真实工作中先在同一连接审阅方案，再提交返回的 `command`；更改模型或选区后应重新提案。直接传策略而非方案时，`revision` 可省略，操作以执行时的当前选区为准。

## 诊断与授权

`diagnose_mesh` 仅检测。`counts` 是各类总数；位置采用当前 Studio 顶点、边或面索引。每组默认最多展示 32 条，`limit` 为 1–4096。`candidate_strategies` 是待审阅的候选，不是授权；`suggestions` 指明何时需要人工选择。`propose_repair` 使用用户的 `strategy`、`budget` 和 `allow` 试算，成功才返回修订绑定的 `heal_mesh` 命令，不提交。没有安全解时检查错误详情与原诊断，不能把失败解释为无缺陷。

| 检测项 | 策略与约束 |
| --- | --- |
| 重复顶点、孤立顶点、重复面、退化面 | `weld` 给 `keep/remove`，仅完全重合且属性一致。`cleanup.remove` 显式列出 `isolated_vertices`、`duplicate_faces`、`degenerate` 的子集。只删解锁区内同向重复面，多项必须逐项改善。重复角点列入 `repeated_indices`；反向重叠面 `opposite_faces` 只提示，不擅自删双面装饰。`relax` 要求仅一个可动退化站点并给正位移预算。 |
| 非法索引、孤立边 | 越界或不完整的已加载索引流返回错误和首个可定位的面、角点与索引，不推断缺失顶点。导入时已拒绝的数据须修正源文件。独立线边在 TRIANGLES 中无记录，`isolated_edges.status=unsupported`。 |
| 边界与局部非流形 | `fill.ring` 逆着现有边界排列，或唯一边界用 `fill_single.max_perimeter_mm`。仅简单平面环，沿法线偏离不得超过 0.0001 mm。`separate_edge` 或 `separate_fan` 需指定 `edge` 或 `vertex` 及所分离的 `faces`。这些操作要 `allow.openings=true`。 |
| 面向、顶点法线 | `orient` 调整不一致绕向，无法消歧即拒绝。`flip_inward` 仅对单个整体朝内的闭壳，考虑镜像变换。`rebuild_normals.vertices` 重算局部面积加权法线；`smooth_coincident=true` 还合计同位置的相邻面。要 `allow.normals=true`。不单改带切线或 Morph 法线依赖的法线。 |
| 自交、重叠、穿透 | `self_hit` 给首对自交面，`penetration` 给其他图元与见证。`separate` 需 `defect`、`direction`、正 `clearance_mm`、正位移预算和完整可移动连通分量。不是任意自交切割器。退化时 `contact_status` 标为未验证；开放面不能据此推断封闭体内部。 |
| 长边、极细三角形 | 仅显式给定正 `thresholds.max_edge_mm`、`thresholds.max_aspect` 才启用相应检测，后者是最长边与最小高之比。`split_long.edge` 同步中分接缝副本；`flip_diagonal.edge` 更换共用内对角线。若指标未改善或其他受检缺陷增加，不提交。 |
| UV 接缝、退化和重叠 | 同位置不同 UV 可能是合法接缝。按套检查三角形内部重叠，共用边或点不算。单图元各套累计最多 1,000,000 对横轴候选，超限报错。`extend_uv.set` 需要唯一可外推站点；`repair_uv` 给 `set` 和 `values`（如 `[[3,[1,1]]]`），仅接受归一化值。要 `allow.uv=true`，已有切线时拒绝使其失效的修改；不自动重排贴图岛。 |
| 材质槽与蒙皮 | `material.material` 指现有材质索引，需完整解锁图元和 `allow.material=true`。`normalize_weights` 需 `allow.weights=true`，负权重或零总权重应显式指定关节与权重。没有自动猜测骨骼绑定。 |

`budget` 必填；新增/删除顶点与面数上限（`max_added_vertices`、`max_removed_vertices`、`max_added_faces`、`max_removed_faces`）及 `max_displacement_mm` 缺省为 0。按有向面多重集合计数，替换一个三角形同时消耗一个删面和一个增面额度。`max_area_change_mm2`、`max_volume_change_mm3` 限制变化绝对值；省略则不限制该量，若要求限制体积但不能测量则拒绝。`allow` 的开关默认关闭。删除带属性的行通常还需 `drop_attributes`，完全等值焊接除外；蒙皮或 Morph 网格改变拓扑需 `deforming_topology`。

`delta` 包含修改索引、增删数、保留顶点的最大位移、面积及体积变化和逐流属性行变化；`before/after` 给拓扑统计和每组前 16 个位置。坐标为世界毫米；使用既有 Q127.128 四舍五入运算，长度使用定点平方根，UV 内部重叠使用宽整数行列式。体积为有向闭壳代数体积之和取绝对值，不是多壳并集；不可靠时为 `null`。测量基于网格静态姿态，动画通道和绑定未改不等于各动作均无变形差异，交付前按需另做 `asset_fidelity` 多姿态检查。旧网格编辑器若仍发现退化、非流形、自交、异常权重等，可能拒绝只解决其中一项的方案。

## 定向验收

`cargo test --release --locked --test universal_heal` 通过公开 CLI 调用 Studio，以独立编码的 MGB 覆盖联合清理、预演、撤销/重做、重放与保存重载、预算与过期方案、开放曲面封口、长边与细三角形、接缝和法线保护、非法索引、断开扇区、闭壳朝向与异常权重。0.6.2 [实测](results.md) 7 项通过，视觉评审与硬件渲染不在本测试内。
