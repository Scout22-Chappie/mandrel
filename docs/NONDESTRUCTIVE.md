# Studio 非破坏式操作栈

**implemented**：在当前 Studio 修订上创建操作栈。一个 `key`（`node`、`primitive`）对应一条局部求值链，场景操作和显式依赖连接各条链。原生工程继续使用现有模板、实例、参数、JSON Pointer 和 `ops`；MGB 保留来源和稀疏修改。不需要先通过质量评分。这里的“冻结”固定操作的计算结果，不是对齐用的 `freeze_contract`，也不产生验证证书。

## 可直接运行：两个实例、参数联动、分支和重放

在装有 Windows 版 Mandrel 的新目录内用 PowerShell 执行。把 `mandrel` 换成可执行文件完整路径也可以。文件输出遵循 Studio 的不覆盖规则。

```powershell
@'
{"materials":[{"id":"base","color":[90,130,180]}],"parts":[{"part_id":"piece","material":"base","shape":{"type":"box","size":[1,2,3]}}]}
'@ | Set-Content -Encoding ascii project.json
@'
[
  {"op":"native_open","path":"project.json"},
  {"op":"save","path":"base.mgb"}
]
'@ | Set-Content -Encoding ascii prepare.json
mandrel studio prepare.json
@'
[
  {"op":"open","path":"base.mgb"},
  {"op":"node_edit","node":0,"action":{"kind":"copy","name":"other","delta_mm":[2000,0,0]}},
  {"op":"stack_add","id":"lift","input":{"op":"modify_region","spec":{"mode":"part","key":{"node":0,"primitive":0}}},"command":{"op":"move","motion":{"kind":"translate","delta_mm":[0,20,0]}}},
  {"op":"stack_add","id":"follow","input":{"op":"modify_region","spec":{"mode":"part","key":{"node":1,"primitive":0}}},"command":{"op":"move","motion":{"kind":"translate","delta_mm":[0,0,0]}},"links":[{"from":"lift","pointer":"/command/motion/delta_mm/1","target":"/motion/delta_mm/1"}]},
  {"op":"branch","name":"base"},
  {"op":"stack_edit","id":"lift","command":{"op":"move","motion":{"kind":"translate","delta_mm":[0,35,0]}}},
  {"op":"branch","name":"high"},
  {"op":"stack_restore","name":"base"},
  {"op":"stack_edit","id":"follow","command":{"op":"move","motion":{"kind":"translate","delta_mm":[10,0,0]}}},
  {"op":"stack_merge","base":"base","name":"high"},
  {"op":"stack_compare","name":"base"},
  {"op":"stack_query","id":"follow"},
  {"op":"session_save","path":"session.json"}
]
'@ | Set-Content -Encoding ascii edit.json
mandrel studio edit.json
@'
[
  {"op":"session_load","path":"session.json"},
  {"op":"stack_query","id":"follow"},
  {"op":"stack_freeze","id":"follow","frozen":true},
  {"op":"stack_edit","id":"lift","enabled":false},
  {"op":"query","key":{"node":1,"primitive":0},"vertices":[0]},
  {"op":"undo"},{"op":"redo"},
  {"op":"stack_apply"},
  {"op":"save","path":"output.mgb"}
]
'@ | Set-Content -Encoding ascii deliver.json
mandrel studio deliver.json
```

合并后查看 `follow.command`（`stack_query` 的 `nodes[0].command`）：X 来自当前分支，Y 来自 `high`，解析后的 `delta_mm` 应为 `[10,35,0]`。最后一次禁用 `lift` 时，`follow` 已冻结，第二个实例保留该结果。相同的命令数组可以放进 MCP `studio` 的 `commands`。保留原始 `base.mgb`、会话和工作目录；`save`、`native_save` 交付的是当前模型，**只有 `session_save` 保留 Studio 操作栈、命令、分支和撤销路径**。`session_load` 重新执行命令并比对模型、栈和修订信息，不从文件读入可执行缓存。

## 操作和边界

- `stack_add` 要求新的 `id` 和完整 `command`。`move`、`set_positions`、`retopology`、`rebuild`、`mesh_edit`、`adaptive_refine` 同时要有独立的 `input`：`region`、替换式 `modify_region` 或带显式 `key`、不含 `save_as` 的 `selector_apply`。可读既有 `named`/`binding` 或 `selection_ref`；不可用依赖临时选区的增减、扩展或保存新名字。`node_edit`、`native_edit`、`form`、`blockout`、`redline_edit`、`asset_edit`、`heal_mesh`、`solve_constraints` 直接用其自身输入，不传 `input`。不接受输出文件、任意任务、嵌套栈或回放命令。
- `stack_edit` 的 `command` 必须完整且同类型；`input` 重新指定选区。也可设置 `enabled`、`depends_on`、`links`。`stack_duplicate` 用 `id` 和 `new_id` 在原项之后插入，可指定新 `input`。`stack_reorder` 的 `order` 是所有 ID 的完整排列。`stack_delete` 删除后该栈内不再分配此 ID。先移除指向该项的显式依赖。
- `depends_on` 是必须先计算的 ID 数组；`links` 通过 JSON Pointer 从先前节点的 `/command/...`（已解析参数）或 `/result/...` 复制数值到本命令已有的数值参数。支持 `motion` 的非索引参数、`native_edit` 的 `changes/*/value`、`solve_constraints` 的 `set`、位移、厚度和部分网格动作标量。不会自动换算单位。原生尺寸通常是米，Studio 世界坐标为毫米。不得把操作名或几何索引当参数链接。跨批次使用 `links`，不要用只解析一次的 `$step` 代替依赖。
- 编辑回报 `evaluated`、`reused`、`blocked` 和 `order`。禁用某项使同一对象的隐式链绕过它，显式依赖该项的节点停止输出并传播 `blocked`，重新启用后恢复。依赖逆序或成环报 `dependency_cycle`。查询 `stack_query`，可用 `key`、`offset`、`limit`（默认 50，1–512）筛选和分页；指定 `id` 展开 `spec`、求值命令、结果、局部到世界变换和绑定证据。`revision` 标记操作配置修订，`generation` 标记最近一次实际计算。失败的批次不会在图里留下半成品，错误随调用返回。
- `stack_freeze` 的 `frozen:true` 固定当前操作结束时该图元的**完整结果**而非固定增量；`false` 解除并重新求值。跨场景屏障或索引来源变化时可能需要先解冻。`stack_apply` 将当前显示结果作为后续编辑起点、清空活动栈；有 `blocked` 项时先解决依赖。应用前可 `checkpoint`，也可直接 `undo`、`redo`。栈外的普通编辑使图变为 `detached`；撤销外部编辑或 `stack_apply` 后再建栈，避免重算时覆盖外部修改。
- `checkpoint`、`branch` 都保存完整修订；`stack_restore`、`checkout` 按 `name` 恢复。`stack_compare` 比较命名版本与当前栈、顺序和几何。`stack_merge` 需要 `base`（共同起点）和 `name`（传入版本），以当前版本为另一方。只在相同栈根上按 ID 三方合并；支持不同项的修改、单边重排以及分别追加到不同图元的操作。双边不同修改、同一范围并发追加、歧义顺序或外部修改返回 `merge_conflict`，不做“最后写入覆盖”。

## 拓扑和实例

**partial**：图元键、对象名与网格、生产操作修订、顶点数、三角形连接和删除记录共同保护索引输入。顶点、边、面、命名区域和原生数组路径不能仅凭序号跨越来源变化。即使另一条分边命令也生成顶点 8，原来绑定 8 的操作不能直接改绑。整件 `mode:part` 等语义选择用于不含显式索引的位移，可重新求值。不能安全确认时返回 `unresolved`、`candidates` 和 `rebind`，整个事务不提交。先禁用受影响项，修改生产者，再用 `query` 查看新几何，最后通过 `stack_edit` 指定新 `input` 或确认同一索引仍适用后显式 `enabled:true,rebind:true`。不会自动猜测最近顶点。旧的 `amend` 仍按会话日志索引工作，不可用它绕过已保存的栈绑定。

局部链缓存复用原来源与修改；跨对象约束、曲面路径、屏幕遮挡、实例图、原生项目重新求值和涉及绑定的拓扑操作采用保守的场景屏障，可能使更多下游节点失效。局部修改默认只作用于当前实例；可用 `node_edit` 的 `isolate`、`copy`、`apply_shared` 显式控制实例，仍受原实例命令的静态场景、绑定和属性限制。原生模板共享或实例级改动由 `native_edit` 的目标路径决定。**unsupported**：跨独立打开的文件自动合并、自动猜测不明确的拓扑对应、任意脚本节点、跨进程直接复用内存缓存。
