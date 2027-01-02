# 游戏资产

从原生工程或高精度 MGB 保留主档。以下操作无需初始化显卡。例子用仓库自带的、可重建的双件场景；盒子的锐边会阻止减面，这是保护条件生效，不是已达到半面数。

```powershell
mandrel export examples/universal/scene.json -o target/example.glb --preset strataweave --metadata examples/universal/strataweave.json --dry-run
mandrel export examples/universal/scene.json -o target/example.glb --preset strataweave --metadata examples/universal/strataweave.json
mandrel validate-target target/example.glb --target strataweave
mandrel inspect-runtime-budget target/example.glb
mandrel optimize target/example.glb --profile game
mandrel generate-lod target/example.glb -o target/low.glb
mandrel generate-collision target/example.glb -o target/proxies.json
```

`inspect-runtime-budget`、`generate-lod`、`generate-collision` 可读 MGB、GLB、glTF、OBJ、STL、PLY，参数文件用 `--config file.json`。MCP 名称将连字符换为下划线，传 `path`、可选 `options` 对象，生成类可传 `output`、`dry_run`。Studio 用最后一步 `{"op":"runtime_asset","action":"generate_collision","path":"asset.glb","options":{"kind":"sphere"},"dry_run":true}`。这是独立文件作业，不消费会话未保存的补丁。生成类复用交换预检、暂存、解析和回读；拒绝覆盖输入，已有输出可被替换，不在会话撤销栈中。

## LOD 和优化

`generate-lod` 缺省生成 `name.lod1.glb`；指定 `-o first.glb` 时后续为 `first.lod2.glb` 等。按源网格定义而非场景重复提交统计目标。可只传 `{"target_triangles":8000}`，或 `{"ratio":0.5}`（默认比例），也可：

```json
{"levels":[{"ratio":0.75,"max_error_m":0.002},{"target_triangles":1200,"max_error_m":0.01}]}
```

目标为正、不递增且不超过源面数；比例属于 (0,1]，以原始总数为基准。误差上限非负、不递减，可用顶层 `max_error_m` 作为默认。基于端点折叠保护连通分量、材质边界、折角、主轴轮廓和 UV 缝边，拒绝翻面和非流形变更。按原行复制剩余 UV、法线、切线、蒙皮、Morph 和自定义流。只处理 TRIANGLES，不重建删掉的细节。

`lods[]` 对照 `triangles`、`target_triangles`、`target_reached`。`geometric_error_m`、`mean_geometric_error_m` 是基础姿态原顶点到最终代表点的局部最大及平均距离，含 binary32 位置舍入；另列 `silhouette_deviation_m`、`attribute_changes`、`pose_samples` 和 `pose_error_m`。`max_error_m` 限制局部及采样姿态位移。未达标时查看 `stop_reason`、`rejections`。有限方向与离散动作采样不能保证所有视角或连续时间的 Hausdorff 上界。

**交付预设与独立工具不同**。StrataWeave 的 `lod.levels` 每项还必须有正的 `distance`（米），严格递增。例：`{"lod":{"levels":[{"distance":10,"ratio":0.75},{"distance":30,"ratio":0.5}]}}`。输出同一 GLB 内的多个 Scene，保留基础场景及附件引用。独立 `generate-lod` 仍生成单独文件，不携带引擎切换策略。

`optimize` 只读 GLB，默认输出 `name.game.glb`。将最大值小于 65535 且没有复用为顶点或实例属性的 uint32 索引压为 uint16，报告 `narrowed_accessors` 和 `index_bytes_saved`，不移动顶点、不删材质、不合并独立实例。没有可缩窄索引时节省为零；文件总大小还受布局和 JSON 影响。变更主 GLB 后重新生成配套元数据。

## 碰撞体

默认 `name.collision.json`。例如 `{"kind":"compound","usage":"dynamic","nodes":[0,1],"max_parts":4,"max_error_m":0.03}`。`kind` 可为 `box`（默认）、`sphere`、`capsule`、`convex_hull`、`compound` 或 `static_triangle_mesh`。`usage` 可为 `static`（默认）、`dynamic`、`trigger`、`query`；静态三角网仅可 static/query。缺省遍历所有网格节点。`max_colliders` 限总数，`max_parts` 限各复合体的盒数（默认 8），`min_thickness_m` 是盒/复合体的正厚度下限。凸包和静态网格的 `max_vertices`/`max_triangles` 分别至少 4/4 和 3/1。约束不可满足时报错。

`colliders[]` 引用 node、mesh 和可选 GPU instance，坐标为默认姿态**世界米**，不能再乘一次节点矩阵。`error_m`、汇总 `max_error_m` 为双向表面采样，不证明连续误差或保守包围；预算简化后的凸包可能切掉原始点。复合体按三角形重心分组，不是精确凸分解。支持默认蒙皮和 Morph；不组合 GPU 实例扩展与蒙皮/Morph。不是动态物理模拟。

上文是独立 `generate-collision` 的世界空间测量。StrataWeave 预设的 `collision` 发布节点局部描述符，世界测量移入 `collision.world_colliders`。刚性单关节蒙皮可跟随关节；混合蒙皮及形变只提供默认姿态代理。盒子和胶囊无法用局部 TRS 精确还原时拒绝。网格型碰撞引用源 Mesh，而非替换成简化后的网格；物理参数放在 `physics`。也可直接传入 `colliders`，与 `collision` 互斥。

## 模板、挂点与局部覆盖

原生 `templates`、`instances`、`share_mesh` 见 [HYBRID.md](HYBRID.md)。Studio `node_edit` 新增 `{"kind":"instantiate","name":"arm-B","translation_mm":[500,0,0],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]}`。以 `node` 指定一棵静态子树，可选 `action.parent`；根使用给定的父空间 TRS，未指定旋转或缩放用单位值，后代保留局部变换。返回 `copies` 旧到新节点索引，复制对象存 `extras.mandrel_id`。单场景、无动画或蒙皮，节点 extras 须可存对象；重名拒绝。`asset_edit` 只改某个实例材质或顶点，保存按需分离；`apply_shared` 显式广播。运行时覆盖和任意挂点见 [STRATAWEAVE.md](STRATAWEAVE.md)。

## 预算

以下是 Mandrel 独立指标，按整个文件统计，不等于某一级 Scene。正式 Sidecar 只接受[引擎七项预算](STRATAWEAVE.md)，对整个源的解码和单级实例展开分别限额。

`--config` 直接传入上限对象，例如 `{"triangles":50000,"max_texture_dimension":2048,"gpu_bytes":67108864,"draw_calls":24,"max_influences_per_vertex":4}`。上限为含端点非负整数；未指定项只测量。超预算返回 `runtime_budget_exceeded` 和 `details.violations[]` 的 metric/actual/limit。

- `triangles`、`vertices` 是全部网格节点提交数，含 EXT 实例倍数；`instances` 计实际实例，`draw_calls` 每节点每图元一次，非按相机可见性。
- `submeshes`、`unique_triangles`、`morph_targets` 按被引用网格，`unique_vertices` 按 POSITION 访问器。`bones` 为所用 skin 的不同关节数；`max_influences_per_vertex` 数实际正权重。
- `material_slots`、`textures` 按声明资源；`max_texture_width`、`max_texture_height`、`max_texture_dimension`、`texture_dimensions` 按被选图片。`gpu_bytes` 以去重流、binary32 几何、至少 16 位索引、变换及关节矩阵、形态权重和图片存储估计，细分见 `gpu_breakdown`。RGB 估作 RGBA，按采样器估 mip，KTX2 使用已有级，Basis 估为 BC7。不是驱动峰值、着色器开销或所有引擎的实际驻留量。
