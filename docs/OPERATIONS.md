# 操作发现与几何测量

联合编辑的 `primitives` 可列出不同节点，顶点号为各自源行号。`chord_tolerance_mm` 和可选 `max_segments` 控制角点自适应细分；显式 `segments` 锁定采样。见[三节点命令](../acceptance/fillet/precision/cross.json)。

`describe_schema blend_corner` 与 `describe_schema rebuild_fillet` 列出 `primitives`、`scope:local` 和 `local_margin_mm`。联合窗口先按 `primitive_ranges` 区分图元，再按 `window.primitives` 映射回源。`action.material_partition` 记录交汇盘的材质来源和接缝行数。见[特殊情形](FILLET_REPAIR.md)。

`capabilities.fillet_operations` 列出 11 个[圆角操作](FILLET_REPAIR.md)。使用 `mandrel describe_schema rebuild_fillet` 查看预算与采样参数。CLI `studio` 命令数组和 MCP `studio` 的 `commands` 共享协议。示例见 [repair.json](../acceptance/fillet/repair.json)，其中 `$step` 引用仅对相同修订有效。

在仓库根目录运行，使用已编译的 `mandrel`：

```powershell
mandrel capabilities
mandrel list_operations 0 256
mandrel describe_operation selector_apply
mandrel describe_schema move
mandrel list_parameters solve_constraints
mandrel list_examples mesh_edit
mandrel query_limits
mandrel query_supported_formats
mandrel query_asset_capabilities examples/universal/scene.json
mandrel query_operation_support examples/universal/scene.json native_edit
mandrel query_operation_support examples/universal/scene.json save glb
```

**implemented**：以上也可用作同名 MCP 工具，或 Studio 的 `op`。单操作描述传 `name`；`list_operations` 传可选 `cursor`（从 0 开始）、`limit`（1–256），末页返回 null。`query_asset_capabilities` 可在 Studio 中省略 `path` 使用当前场景。MCP 的 `tools/list`、`skills(operation)` 另含原生工程和整数工具；`list_operations` 列的是 Studio 命令，不把只在原生 JSON 或整数作业内合法的子表达式当作 Studio 命令。

命令表从实际 serde 标签生成。`describe_operation` 给出 `inputSchema`、`outputSchema`、`previewable`、`changes_topology`、`affects_attributes`、`undoable`、示例及适用条件。`move.motion`、`mesh_edit.action` 等通过 `oneOf` 展开。`resume_alignment` 的参数必须从真实失败报告的 `error.details.recovery.resume` 取得，不能编造修订号。`examples/universal/commands.json` 为命令参数词典，不是一个从头到尾执行的批次。**partial**：旧操作部分输出只描述对象类型，数值间约束、按模式变化的合法范围、递归表达式和自定义反序列化仍由相应命令解析器判定，不能把 Schema 校验当作成功执行。

## 先查询本次操作，再提交

`query_operation_support <资产> <Studio 操作名> [目标扩展名] [--strict]` 用于结构检查；传单个 `request.json` 时文件是参数对象（不含外层 `op`）。同名 MCP 工具直接接收该对象；Studio 命令添加 `op`。例如：

```json
{
  "path":"examples/universal/scene.json",
  "command":{"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/0","value":2}]},
  "target_format":"json",
  "strict":true
}
```

- `path` 指独立文件，不覆盖当前会话。省略时读取当前 Studio 工作修订；跨调用需同一 MCP 连接。传 `operation` 或完整的 `command`，两者都有时名称必须一致。可传 `key:{node,primitive}` 限定测量，不能与命令或活动选区冲突。`key` 不是授权选择；区域编辑仍须先用 `region` 或 `selector_apply`。原生动态工程的完整属性用 `query_asset_capabilities` 查看，Studio 的原生参数试算只接收 `native_open` 能打开的静态 JSON。
- `supported` 表示资产及命令是否满足已检查的条件，`ready:false` 和 `reasons` 提示待补条件。`checked:structural` 只核对结构与已知条件，**不表示命令已经成功执行**。对可预演的完整编辑命令，`disposable_trial` 使用实际命令执行器试算；`rejected_trial` 的 `failure` 保留拒绝原因。操作查询不写文件、不改变撤销栈或日志。文件锁、目标重名、运行时 GPU、外部宿主均不在此试算中。
- `attribute_preservation` 分别报告位置、法线、切线、UV、颜色、蒙皮权重、Morph、自定义属性、动画、材质及共享实例。`vertex_numbering` 区分保留、尾部追加、保存压紧和静态展平。`added_slots`、`removed_slots` 统计整个待交付修订累计槽位，不是单次操作增量。用 `estimate_effect` 看试算前后补丁，用 `preview_operation` 看编码差异，用 `compare_revision` 看真实提交与检查点的差异。
- `resource_estimate.geometry_bytes` 为作用范围按实例展开的一份定点位置和三角索引工作集，不是峰值工作集或 GPU 显存；`vertex_stream_bytes` 按有效顶点和所有现有属性行的实际宽度计算。`source_mgb_bytes` 为编辑容器大小；`encoded_output_bytes` 为整场景试编码大小，含附属文件。交换格式试算使用 `asset.<扩展名>`，实际外部资源文件名长度会影响文本字节数。`target_format` 只选定交付视图，不改变实际编辑目标。默认原生编辑为 JSON，导入场景为 MGB；原生 `save` 只保存 Studio 几何预览，不等于 `finish_asset` 的原生导出。
- `strict`、`allow_loss` 和 `loss_ids` 见 [属性保真](ASSET_EDITING.md)。失败时查看 `error.details.parameter`、`actual`、`expected`、`location`、`rollback_status` 和 `suggestions`。`recovery_actions` 是可执行的查询建议；依赖当前场景的命令需先恢复被回滚的打开操作。`scene_query` 修订不匹配时要从新首页重新取游标。

## 运行时文件操作

`capabilities.runtime_operations` 返回可用动作。Studio 仅使用独立文件，不隐式保存当前修订。例如：

```json
[{"op":"runtime_asset","action":"inspect_runtime_budget","path":"asset.glb"}]
```

`action` 可取 `inspect_runtime_budget`、`generate_lod`、`generate_collision`、`optimize`、`validate_target`。`options` 使用对应同名 MCP 工具的参数对象；用 `describe_schema runtime_asset` 的 `oneOf` 查看分支。输出动作可传 `output` 和 `dry_run:true`；检查动作不接收输出路径或预演写入。该命令必须是批次最后一项，不能有待提交的 Studio 文件，不写回放日志、不支持撤销、`preview` 或 `estimate_effect`。先独立提交所需源文件，再处理运行时派生物。见 [游戏资产](GAME_ASSETS.md) 和 [StrataWeave 契约](STRATAWEAVE.md)。

## 场景证据

```powershell
mandrel studio examples/universal/workflow.json
```

- `scene_query.section` 默认 `nodes`，还可取 `scenes`、`meshes`、`materials`、`textures`、`images`、`cameras`、`skins`、`animations`、`history`、`selections`、`constraints`。默认每页 32 行；需要精确分页时传回 `revision` 和 `cursor`。修订由源字节指纹与已解析日志计算，不是安全签名。历史返回命令摘要，不含贴图或完整命令数组。
- 节点可给 `object_ref`，`fields` 选 `name,children,parent,mesh,skin,camera,extras,weights,local,world,geometry,attributes` 中的字段。资源页标为 source，表示源描述；`geometry` 按当前工作补丁测量。local 平移用文件米，world 列主序平移为毫米。`attributes` 标明源访问器和材质覆写。原生静态预览不是完整的导出材质、骨架或动画表示。
- `spatial_relation` 给 `a,b` 两个 `{node,primitive}`，可给 `faces:[i,j]`、`space:world|local|camera`、`ground_y_mm`、`tolerance_mm`。`a_minus_b_mm` 为两世界包围盒中心的差，local 以 B 为基（含比例）；camera 需要已锁相机。轴对齐布尔值、最近三角面距离和最低点离地间隙均在世界空间计算。面法向夹角由叉积长度和点积的 atan2 求度数。`containment` 是 A 的活动顶点在 B 内的样本比例，不是体积交集；边界点另计。闭合检查按同位置合并接缝再查反向边。未排除自交；开放、定向不一致时不给质心或内部比例。接触穿插证据用 `collision`，局部缺陷用 `diagnose_mesh`。

## 加权变形

在 `region` 或 `selector_apply` 后调用 `move`。示例：

```json
{"op":"move","motion":{"kind":"deform","spec":{"axis":[0,1,0],"center_mm":[0,0,0],"space":"local","falloff":[[0,1],[500,1],[1000,0]],"action":{"kind":"twist","degrees_per_mm":0.02}}},"weights":{"0":0.25}}
```

`space` 为 world（默认）、local、camera；`axis` 非零。衰减距离以所选坐标系的中心计算，首站半径为 0，站间线性，末站后保持末权重，乘以 0–1 的单顶点权重。未选或锁定的顶点不动。坐标和运算使用 Q127.128；与 `move` 相同，计算后验证厚度和受影响面的绕向。变形是离散顶点映射，不自动增密或保证连续曲面无自交。

| action.kind | 输入与作用 |
|---|---|
| bend | 正 `radius_mm`，`toward` 投影至轴的垂面，沿圆弧弯曲；越过弯心拒绝 |
| twist / taper / stretch | `degrees_per_mm`、`slope`（径向倍率为 1 + 轴距 × 斜率）或正 `factor` |
| shear / proportional_edit | `direction,slope` 或 `delta_mm` |
| curve_deform | `path_mm` 折线与 `up`；轴距对应弧长，逐段投影参考向量，超出长度或退化拒绝 |
| shrinkwrap / surface_project | `target:{node,primitive}`，最近三角面点或沿正轴最近射线命中；未命中拒绝 |

已有笼变形、截面、法向位移、屏幕拖动见 `mandrel describe_schema move`。高级形状见 [PARAMETRIC.md](PARAMETRIC.md)，原生雕刻见 [HYBRID.md](HYBRID.md)。
