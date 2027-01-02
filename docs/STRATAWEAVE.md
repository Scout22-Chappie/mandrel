# StrataWeave · `strataweave.asset.v1`

0.7.1 使用 StrataWeave 0.2.0 的正式 Schema 和通用场景导入器语义。协议所有者是引擎；Mandrel 不分发私有仓库的 Schema、SDK、源码或工具。普通构建、公开 CI、离线导出均不需要引擎。旧的 `draft` 同名文件不能改名复用，请从原始工程或 MGB 和更新后的元数据重新导出。

```powershell
mandrel export examples/universal/scene.json -o asset.glb --preset strataweave --metadata examples/universal/strataweave.json --dry-run
mandrel export examples/universal/scene.json -o asset.glb --preset strataweave --metadata examples/universal/strataweave.json
mandrel convert master.mgb -o item.glb --preset strataweave --strict
mandrel validate-target asset.glb --target strataweave --strict
mandrel validate-target asset.glb --capabilities strataweave.capabilities.json --strict
mandrel validate-target asset.glb --sw-asset C:\SDK\bin\sw-asset.exe --strict
```

## 交付集和证据

- `asset.glb` 是独立 glTF 2.0，内嵌 BIN 和图像。右手、Y 向上、米、秒、XYZW；底色和发光 RGB 按 sRGB 解码，Alpha、法线及 ORM 为线性。用 MGB 保留高精度原件。
- `asset.swasset.json` 是 UTF-8、最多 4 MiB 的闭合对象。`schema_version`、`asset_id`、`asset_type`、`source`、`units`、`coordinate_system` 必填。预设写同目录的文件名字符串 `"source":"asset.glb"`；禁止绝对路径、回退和路径分隔符。只有把 Sidecar 本身交给引擎才应用元数据。
- `asset.mandrel.report.json` 保存生产版本、构建模式、协议状态、原始计数、精度、损失、节点标识、碰撞生成参数与世界误差、LOD 指标、能力和预算；`source`、`sidecar` 各含 `uri`、`bytes`、`fnv1a64`、`sha256`。发布时暂存、重新解析并逐字节回读。`validate-target` 有配套报告时复核两个文件身份；第三方文件无报告时 `file_identity:not_verified`。摘要不是签名。最终发布状态以命令输出为准。
- `asset.strataweave.report.json` 由 `sw-asset validate asset.swasset.json --report asset.strataweave.report.json` 生成。两方报告均不作引擎的运行时输入。

`validate-target` 也接受独立 GLB（`sidecar:absent`）。默认使用随 Mandrel 维护的 0.2.0 离线能力子集。`--capabilities` 指定版本化 JSON，`--sw-asset` 执行可信程序的 `capabilities --json` 和实际 `validate`（GLB 及存在的 Sidecar）。两者互斥。也可设置 `MANDREL_STRATAWEAVE_CAPABILITIES` 或 `MANDREL_SW_ASSET` 供导出和预检读取能力，不能同时设置；显式参数优先。**环境变量指定工具只查询能力，不执行导入**。MCP `validate_target` 和 Studio `runtime_asset` 的 `options` 可传 `capabilities` 文件，不允许从资产、作业或 MCP 指定可执行程序。MCP `export.args` 同 CLI，`exchange.jobs[]` 传 `preset` 和 `metadata` 文件路径。

`passed` 仅针对当前命令。`capability_compatible` 区分 `verified` 和 `incompatible`；`profile` 记能力来源、版本和摘要。`engine_import_verified` 仅真实导入成功才为 `verified`。`schema_valid` 留给独立 Draft 2020-12 校验，`runtime_verified` 由实际 Prefab、动作、挂点、碰撞和距离采样决定，`gpu_render_verified` 需实际目标引擎硬件渲染。未执行的层级为 `not_verified`。`sw-asset render` 是 CPU 预览，Mandrel 硬件审阅也不等于引擎 GPU 验收。见[跨项目复现和证据](../acceptance/interop/README.md)。

## 元数据输入

可省略 `--metadata`。示例：[双件工程](../examples/universal/scene.json) 和 [runtime 输入](../examples/universal/strataweave.json)。此文件是生产参数，不是直接复制的 Sidecar。除 `custom_properties` 内部外，拒绝未知或空字段。

| 字段 | 语义 |
|---|---|
| `asset_id`、`asset_type` | 默认文件主名和 `scene`；跨改名复用应显式指定 ID |
| `instances` | 可选 1–65,536 个根 TRS，缺省单个单位根。每个根放置整个 Prefab，而非一个网格。`T × R × S`，旋转为单位 XYZW，缩放各项非零 |
| `node_bindings` | **仅生产端**。`[{"node":1,"id":"rail-B","material_overrides":[{"primitive":0,"material":0}]}]`。稳定 ID 优先显式值、GLB extras 的 `mandrel_id`、`part_id`、最后 `node:N`（只在本次编号下有效）。报告列出绑定。相同覆盖共享网格，不同覆盖仅分离 Mesh 描述，流仍共享。引用不存在或槽重复时报错 |
| `scene`、`lods` | 可选已有场景选择。默认 GLB 默认场景。`lods:[{"distance":10,"scene":1}]`，最多 64 级，同一 GLB 中的不重复场景，距离为正、严格递增，等于阈值时切换 |
| `lod` | **仅生产端**，与 `lods` 互斥。`{"levels":[{"distance":10,"ratio":0.75},{"distance":30,"ratio":0.5}],"max_error_m":0.02}`；每级必须明确指定距离，不能由比例推断。见[简化约束](GAME_ASSETS.md) |
| `sockets`、`anchors` | 各自名称唯一。`name` 必填，`node` 为可选零基节点，局部 `translation`、`rotation`、`scale` 可省。世界矩阵 = 根 × 当前节点世界矩阵 × 附件 TRS；无节点则直接附根。切换可视 Scene 不重映射附件索引 |
| `colliders`、`physics` | 手写局部附件。`box` 用正 `half_extents`，`sphere` 用 `radius`，`capsule` 另需沿 Y 的正圆柱段 `height`，`convex_hull`、`triangle_mesh` 用 `mesh`。物理参数按 Prefab 共享。描述符不是已创建的物理刚体 |
| `collision` | **仅生产端**，与 `colliders` 互斥。自动拟合并变换到节点空间，拒绝不可精确表达的剪切或约束。多关节和 Morph 形体仅保证默认姿态代理，见报告 `collision.bindings` |
| `required_features`、`optional_features` | 名称区分大小写、不能重复或交叉。根据数据补充 `gltf`、`glb`、实际使用的功能、必需扩展和绑定图像能力。能力清单中只接受 `import:supported`；`retained_only` 不表示渲染支持，未知可选项进 `unsupported_optional`。静态清单的 JPEG `build_optional` 不构成解码保证 |
| `budgets` | 仅支持下述七个 uint32 含端点上限。旧的 `triangles`、`draw_calls`、`gpu_bytes` 不是可重命名的等价预算 |

`compatibility.strataweave_budget.metrics` 的 `max_vertices`、`max_triangles`、`max_nodes` 统计整个文件，按解码图元计，不按节点重复。`max_geometry_bytes` 按引擎解码的顶点、索引、子集、辅助流、蒙皮与形态通道，`max_texture_bytes` 按材质引用、按图像及色彩用途去重。`max_instances`、`max_drawn_triangles` 取全部级别各自展开后的最大值，包含根放置和 GPU 实例；逐级见 `scenes`。Mandrel 的独立全图统计和 GPU 估算在 `compatibility.runtime_budget`，不能当作某一级的引擎提交量或显存实测。

预设拒绝不支持的必需能力、非法引用和超预算，`--allow-loss` 不绕过。`--strict` 还会阻止未授权 binary32 舍入或减面删除行；可通过 `exchange` 顶层 `allow_loss` 按 ID 授权。离线预检不是完整导入器，独立 Schema、Khronos、引擎运行时和硬件结果分别保留。
