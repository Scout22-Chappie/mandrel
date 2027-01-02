# Mandrel · Universal 3D Asset Production System

本轮见[资产兼容矩阵](ASSET_COMPATIBILITY.md)、[游戏交付](GAME_ASSETS.md)、[StrataWeave 文件预检](STRATAWEAVE.md)、[性能与精度测量](PERFORMANCE.md)和[实测记录](../acceptance/game/results.md)。`query_operation_support` 在具体输入上查询操作与属性保留；`runtime_asset` 将文件作业暴露给 Studio。`diagnose_mesh` 可传 `thresholds.min_wall_mm`，只对闭合定向三角网的面心作厚度采样。

## 0.6.2 历史基线

基线：本地 master `760c0e6`（0.6.1）。以下矩阵按公开能力划分，不把模块存在等同于用户目标全部实现。`implemented` 指列明的子集，`partial` 有已知边界，`experimental` 是采样或近似能力，`unsupported` 没有路径，`not_verified` 缺本轮证据。数字和验收状态见[执行记录](../acceptance/universal/results.md)。

```powershell
cargo build --release --locked
target/release/mandrel.exe capabilities
target/release/mandrel.exe list_operations 0 256
target/release/mandrel.exe studio examples/universal/workflow.json
```

## 0.6.1 审计与变更

| 领域 | 0.6.1 | 0.6.2 实际接口与证据入口 |
|---|---|---|
| 工程有效性、质量 | 已有独立 check，但自定义契约先过原始笼、等级、材质和贴图门 | implemented：`quality_profile` 先解析，再由 CLI/MCP/Studio 选择路径。无参数或 legacy 保留严格检查；其他预设可叠加、例外及覆盖。见 [QUALITY_PROFILES](QUALITY_PROFILES.md)、`universal_quality` |
| 能力发现 | CLI 帮助、MCP catalog、Studio 命令名已有，缺统一参数入口 | partial：构建时读取 Studio serde 输入类型，CLI、MCP 与 Studio 同名查询；老操作有些输出和前置条件只有概述。[OPERATIONS](OPERATIONS.md)、`universal_workflow` |
| 原生几何 | mesh/solid/csg/cut、loft/lathe/sweep、bevel/wrap、planar、subdiv、BMesh、SDF、field_mesh、ffd 已有 | implemented：有理非均匀曲面与扫掠、变厚、helix；沿用原有布尔和展开，不声称已解决全部相切与混合尺度。见 [PARAMETRIC](PARAMETRIC.md)、`parametric_tests` |
| 网格、局部变形 | 原生 topo_edit 与 Studio mesh_edit 分开，已有多种分边、切割、挤出、桥接、焊接、镜像和补片 | partial：`move.motion.kind=deform` 新增弯曲、扭转、锥化、拉伸、剪切、沿曲线、投射、吸附和比例编辑；保留移动、笼、法线和权重。仍无所有格式和域的任意 grid_fill、solidify、布尔属性追踪 |
| 选择与画面 | 区域、拾取、标定和图像证据已有；选区组合与失效处理不统一 | partial：`selector_frame/query/apply/list`，集合、邻接、几何、跨对象和可见性，命名与过期拒绝。屏幕只针对可投影的不透明源姿态。`universal_selector` |
| 非破坏建模 | 原生模板、变体、indexed_patch、历史与 amend 已有，未提供稳定 ID 栈 | partial：`stack_*`，依赖、缓存、冻结、三方合并、来源失效和显式重绑；`session_save/load` 保存图，不把求值缓存写进模型。[NONDESTRUCTIVE](NONDESTRUCTIVE.md)、`universal_stack` |
| 参数与装配 | params、resolve、assembly、contact、motion、fit、路由和标定约束已有局部能力 | partial：`solve_constraints` 联动原生字段和装配观测，显式预算、残差和失败状态；无任意非线性全局解保证。[CONSTRAINTS](CONSTRAINTS.md)、`universal_solver` |
| 已有资产 | MGB 稀疏补丁、共享实例、重心插值、GLB/glTF 布局展开已有；缺统一能力与回读 | partial：`query_asset_capabilities`、`asset_edit`、`asset_fidelity`，按源槽修改法线、UV、颜色、权重、Morph、已有蒙皮与材质绑定。不是骨架创建器或任意属性全局重投射。[ASSET_EDITING](ASSET_EDITING.md)、`universal_asset` |
| 有机建模 | 通用场、笼、曲面、原生笔刷已有，human、species、hair 的额外条件局限于专门工作流 | partial：扩充压力、遮罩、纹理、对称、局部拓扑、笔刷、度量；experimental：采样表面误差和轮廓估计，三角配对不是独立四边网格。`universal_sculpt`、[HYBRID](HYBRID.md) |
| 修复 | inspect_defects、repair_auto、局部 mesh_edit 已有，缺统一预算和比较 | partial：`diagnose_mesh`、`propose_repair`、`heal_mesh`；不擅自补洞、拆交或覆盖属性。[修复策略](../acceptance/universal/repair.md)、`universal_heal` |
| 交换 | 现有场景与纹理格式、外部预设已实现，缺整批预检与恢复 | implemented：dry_run、strict、allow_loss、overwrite、atomic_batch、continue_on_error、resume、verify_after_write；非跨盘同时可见、非断电保证。`universal_exchange`、[EXCHANGE](EXCHANGE.md) |
| 观察与恢复 | 离屏 PBR、诊断通道、单图、灰模、事务、撤销、重放已有 | partial：`scene_query`、`spatial_relation`、`estimate_effect`、`preview_operation`、`compare_revision`、`validate` 与失败位置。顶点内部采样不是体积重叠率；不随意推断图像审美。[AGENT_WORKFLOW](AGENT_WORKFLOW.md) |
| 资源 | 已有增量原生求值、BVH、GPU 缓存和反馈预算；百万面配对缺验证 | partial：一次构建多部件 Studio 预览、共享不可变命令、缓存源指纹、按需点查询。[性能测量](../acceptance/universal/performance.md) |
| 外部验收 | 有单图、整数 oracle、材质、交换与 Meridian 专项，缺公开 30 类任务 | [独立客户端及留出协议](../acceptance/universal/README.md)。几何、重放、属性、出图、主观评审分别记录 |

## 明确不承诺的范围

- `unsupported`：任意跨实例/跨文件自动合并、模棱两可的顶点身份自动猜测、任意骨架层级重写、任意拓扑上有保证的无损属性重投射、跨分辨率独立细节层、任意引导线全局四边重拓扑。FBX、USD、Alembic 非本版范围。
- `partial`：开放三角面可通过 Studio/交换正常编辑和保存，不取消原生实体运算、UV 和约束本身的先决条件。`production` 预设不等于 `legacy`。布尔仍沿用部件材质，不保证共面、薄壁、内腔及微间隙的任意组合都求解。没有新增整场取消协议、显存分配器或通用局部重烘焙管线。
- `not_verified`：缺少独立评审员和冻结后未见资产的项目，不用自动指标代替。Windows CI 的完整执行需另看实际作业。历史日志只代表其标注的版本。
