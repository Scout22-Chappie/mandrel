# 已有资产的局部编辑

[跨节点联合编辑](../acceptance/fillet/precision/cross.json) 以节点和图元共同确定实例，不改变未授权的共享实例。指定角点弦高时，边界细分会替换相邻面并生成独立属性行；先预演检查 `changes.primitives`、`after.audit.max_seam_gap_mm` 和 `after.corner.chord_measure`。

跨材质缝需在主选区外显式传入 `primitives`，以 `primitive_ranges` 对照联合编号。联合窗口另用 `window.primitives` 回查源行。角点接缝新增副本计入总预算。来源不唯一的跨图元新面、缺少必要缝边副本授权、外围碰撞或合计预算超限时整组回滚。见[双材质骨骼与 Morph 缺口样例](../acceptance/fillet/assembly/corner.json)。

[已有圆角修复](FILLET_REPAIR.md) 默认保留原始索引、UV、权重和 Morph。几何正确但高光异常时用 `repair_fillet` 的 `strategy:normals_only`。重建前预演，查看 `changes.attributes` 和 `after.attributes`；授权变形网格重建不等于所有动画姿态已经通过验证。跨图元材质缝不能仅移动其中一侧。

先用 `query_asset_capabilities` 查明实例、图元与属性。传 `path` 会独立读取文件，不打开或替换当前场景；省略 `path` 则查看当前修订。`primitives` 按 `key:{node,primitive}` 列出实例、材质、属性、形态目标数以及局部、拓扑、材质编辑能力。`instances` 是引用同一源网格的节点。`bones` 给出每副蒙皮的关节表，`animations` 列出通道。`risks` 和 `lossless_export` 区分可读取、可编辑和可无损写出的范围；拓扑能力不是任意操作都能成功的保证。

以下示例要求节点 0 的第一个图元已有 UV0 和材质槽 1，且所改顶点未被锁定：

```json
[
  {"op":"open","path":"source.glb"},
  {"op":"query_asset_capabilities"},
  {"op":"asset_edit","key":{"node":0,"primitive":0},"edits":[
    {"kind":"uv","set":0,"vertex":2,"uv":[1,0]},
    {"kind":"material","material":1}
  ]},
  {"op":"asset_fidelity","strict":true},
  {"op":"save","path":"local.mgb"}
]
```

## 操作试算和交付损失

`query_asset_capabilities` 逐个检查位置与索引访问器，在一次查询内共享验证结果；仍按每个实例的实际工作补丁报告顶点、面和材质槽。`vertex_bytes` 为单顶点全部属性（含 Morph）的有效字节数，不含步长填充。查询结果不是几何流形或动画质量证书。

对具体编辑用 `query_operation_support`，而不是只看 `topology_edit`。例如对输入的第 0 个图元先试算再提交：

```json
[
  {"op":"open","path":"source.glb"},
  {"op":"selector_apply","key":{"node":0,"primitive":0},"expr":{"kind":"all"}},
  {"op":"query_operation_support","command":{"op":"mesh_edit","action":{"kind":"subdivide","faces":[0]}},"strict":true},
  {"op":"mesh_edit","action":{"kind":"subdivide","faces":[0]}},
  {"op":"asset_fidelity","strict":true},
  {"op":"save","path":"edited.mgb","strict":true}
]
```

查询与 `save` 默认报告 `loss_ids`，不强制额外检查。`strict:true` 拒绝未授权损失；提供 `allow_loss` 数组时只允许列出的 ID，空数组禁止全部，重名或未知 ID 拒绝。`operation_loss` 的 `details.blocked_loss_ids` 列出阻止发布的项目。严格查询还会以 `operation_unavailable` 拒绝已知缺失的前提或失败的试算。若本次要改命令或选区，应使用新命令重新试算；查询不会给稍后的不同命令授予许可。要拦截实际发布，请在 `save` 也传相同政策。

| ID | 说明 |
|---|---|
| `source_vertices` | 原始顶点槽被删除，保存时可能压紧其余编号 |
| `attribute_rounding` | 活跃行发生量化，或重心插值触及归一化整数属性，按潜在舍入保守报告 |
| `opaque_interpolation` | 新插值点的自定义属性只能选取一个角点 |
| `native_preview` | 从原生工程通过 Studio `save` 导出的是几何预览；保留 JSON 请用 `native_save`，求值后导出请用 `finish_asset` |
| `unverified_transfer` | 仅查询拓扑操作名，未提供可试算的完整命令 |
| `binary32`、`linear_maps`、`attributes`、`hierarchy` 等 | 使用实际交换编码器的损失 ID 和精度报告，见 [交换格式](EXCHANGE.md) |

`lossless_save` 只表示报告中没有上述损失，不等于字节相同、原文件布局可复原，或未改变用户明确要求编辑的内容。`strict_ok` 计入本次授权。检查针对当前修订累计待交付风险，不能替代 `asset_fidelity` 的实际编码回读和姿态采样。`asset_edit.strict` 是单次行写入控制，不能用交付白名单绕过。

## 编辑范围

`asset_edit` 的 `edits` 非空，每个槽位每次只能改一次。编辑使用当前源顶点号（含尚未压紧的新顶点），不按空间位置合并缝边。有同一图元的活动选区时，顶点必须属于可编辑部分。默认仅修改本实例，保存时才按需分离共享网格并追加有变化的数据；不重建无关物体。`undo`、`redo` 对整次修改生效。需要广播网格改动时显式执行现有的 `apply_shared`，不要用于节点自己的骨架绑定。

| `kind` | 参数及含义 |
| --- | --- |
| `attribute` | `vertex,name,values`。修改现有 `NORMAL`、`TANGENT`、`COLOR_n`、`TEXCOORD_n` 或 `_` 开头的自定义属性。法线和切线方向须为单位向量；切线第四项为 ±1。颜色在 0 至 1 之间。支持定点及无符号 8/16 位编码。 |
| `uv` | `vertex,set,uv`，`set` 从 0 开始。实数 UV 可超出单位方形；归一化整数不能越界。修改坐标不自动重烘焙贴图。 |
| `recalculate_normals` | `vertices`，按相邻面面积加权重算已有局部法线；不跨不同顶点号平滑。 |
| `skin` | `vertex,joints,weights`，按关节表下标给出不重复的骨骼和正权重，合计为 1。例如 `{"kind":"skin","vertex":2,"joints":[0,1],"weights":[0.25,0.75]}`。替换该顶点全部现有影响组；超出容量、骨骼越界或正权重舍入为零时拒绝。 |
| `rebind_skin` | `skin` 是已有蒙皮编号。改的是**整个节点**，会检查该节点所有图元；不会改写其他实例、骨骼层级、逆绑定矩阵或动画关键帧。 |
| `morph` | `vertex,target,name,delta`，替换指定目标已有的 `POSITION`、`NORMAL` 或 `TANGENT` 三分量增量。这里的位置增量使用资产局部米，不是 Studio 世界毫米。 |
| `material` | `material` 是现有材质下标。仅替换图元绑定，不改材质定义、贴图或其他实例的槽位。 |

`asset_edit.strict` 默认 `true`，拒绝本次需要整数舍入的写入。明确接受舍入可传 `false`，结果 `rounded` 列出受影响的流和顶点。无效索引、缺失属性、无实际变化及姿态错误不会因此放行。

## 几何、拓扑与交付

用 `region` 配合 `move`、`set_positions` 修改几何。`mesh_edit` 提供分边、合并、减面、挤出和镜像等；`rebuild` 替换局部三角片。按 [Studio 说明](STUDIO.md) 选择范围与约束。分边传 `seams:true` 在位置重合的各条缝边分别传递属性。插入时按当前三角形重心插值多套 UV、颜色、法线、切线与形态增量；方向归一化，切线手性冲突会拒绝。蒙皮按骨骼合并后在所有影响组内归一化，超出影响容量会拒绝。自定义属性按最大重心分量的角点复制原始字节，并列时取较小顶点号。合并不得跨越属性不连续处。镜像需完整连通块，会变换方向、形态增量并反转三角绕序和切线手性，不推测左右骨骼对应关系。

`list_examples mesh_edit` 包括 `solidify`、`grid_fill`、`array`、`decimate`、`remesh` 和带分段数的 `bridge`。这些参数示例不是对任意输入均成立的选区。已有 UV 的墙面生成需指定 `wall_uv:[[u0,v0],[u1,v1]]`，不要把重用角点数据当作完整重新展开或重烘焙。

`asset_fidelity` 在内存中回读当前 MGB 编码，核对各实例材质、索引、属性行和姿态顶点。默认检查绑定状态及各动画从零至结束的首、中、尾时刻（去重）；可用 `poses:[{"animation":0,"time_s":0.25}]` 加测。`max_pose_error_mm` 对比**当前编辑状态与编码回读**，不是相对原模型的变形幅度，也不能证明采样之间无碰撞。`old_to_new.moved` 仅列压紧时改号的顶点，`removed` 为删除项，其余不变；`added` 保留插入时的源三角顶点与权重。保存后重开会以新文件重新建立编号和比较基准。

- `preserved`：保留；`exact`：按指定值写入；`reconstructed`：插值重建。
- `approximate`：有舍入、姿态偏差，或插值涉及归一化整数、自定义数据等潜在近似；`lost`：源顶点被删除；`unsupported`：不能完成验证。
- `asset_fidelity.strict` 默认 `false`，传 `true` 时拒绝近似、丢失或无法核验的结果。将它放到同批次 `save` 之前即可阻止发布并回滚该批次。普通保存不会隐式执行验证。

GLB/glTF 读取时会处理交错步长、偏移和稀疏覆盖，转为可编辑流。原文件排布不是导出承诺。MGB 保留未修改的源数据；导出 GLB/glTF 仍可能发生二进制 32 位舍入，静态格式可能丢失骨骼、动画、形态和材质。参见 [交换格式说明](EXCHANGE.md)。
