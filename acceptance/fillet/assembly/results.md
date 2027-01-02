# 0.7.4 · 跨材质交汇、联合窗口与全局装配验收

Windows x64，Intel Core i7-6800K @ 3.40 GHz，Cargo test profile，ThinLTO 关闭。以下为一次单线程定向运行的墙钟耗时，不是多次采样分位数。测试模型由 Mandrel 生成。

## 跨材质角点

| 实例 | 分区 | 新几何点 | 额外缝行 | 新三角面 | 弦高 mm | 报告 |
|---|---|---:|---:|---:|---:|---|
| [双材质 Hermite 缺口](corner.json) | 对边对应 | 3 | 1 | 16 | 0.040500 | [测量与回读](report.json) |
| [三材质 R5 球角](sphere.json) | 边缘扇区 | 25 | 5 | 72 | 0.141922 | [测量与回读](sphere/report.json) |

两例 `after.audit.self_intersections` 均为 0。前者为边中点采样，后者为球面三角形极值。R5 样件实测最大顶点径向误差 1.516×10⁻³⁶ mm；这不是离散弦高。样件特意保留粗边界以验证分区，**不满足 0.01 mm 弦高**。在 `sphere.json` 第三条命令加入 `"chord_tolerance_mm":0.01`，实跑 MCP 返回 `fillet_precision_exceeded` 和 `session_rolled_back`。不能靠增加内部层数解决过粗的固定边缘。

另测已有三材质扇盘替换、角点固定顶点、锁定缝边、总预算、自动策略预演、整批失败、撤销重做与保存重放。双材质夹具重载后逐行比对两个图元各 28 行旧 UV、关节、权重、Morph，新增 4 行检查独立 UV 岛、权重和与变形增量。`preservation.morph:false` 不代表已有 Morph 被清空：拓扑变化时不能宣称整条流逐字节不变。未证明所有动画姿态。两个 `local` 示例在 CLI 与 MCP 中均提交、通过 `asset_fidelity.strict_ok`，且 `action` 与普通联合求解一致。

NVIDIA GeForce GTX 1050 Ti，D3D11 FL 11_0，Debug Layer 开启，384×384。两次物理硬件输出 44 张 PNG 逐个 `cmp` 一致。宏观图按交汇盘取景，角点补片在封接后覆盖原缺口。截面、曲率和误差热图仅采样第一条入射带，不把灰色区域解释成零误差。

| 检查 | 修复前 | 修复后 |
|---|---|---|
| 三材质线框 | [缺口](sphere/before_wireframe.png) | [球角](sphere/after_wireframe.png) |
| 三材质斑马纹 | [缺口](sphere/before_zebra.png) | [球角](sphere/after_zebra.png) |
| 双材质金属反射 | [缺口](before_metal.png) | [补片](after_metal.png) |
| 双材质法线 | [缺口](before_world_normal.png) | [补片](after_world_normal.png) |

## 百万面窗口

| 图元 | 总三角面 | 窗口面 | 首次检测 ms | 缓存检测 ms | 修复 ms | 重建 ms | 测试进程峰值工作集 B |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1,000,020 | 38 | 473.063 | 3.105 | 93.746 | 151.463 | 202899456 |
| 2 | 1,000,020 | 56 | 416.318 | 4.128 | 146.013 | 196.162 | 144011264 |

双图元各有一张 500×500 格平面，圆角在索引流末端，两个材质各选 12 行，主图元编号大于附加图元。修复仅移动同一损坏点的两份存储行，重建各增加 8 行；逐项比较两侧各 500,000 个非圆角三角形索引不变。首次检测从已有选区开始，修复和重建独立复用同修订缓存，不含打开/保存文件。峰值以 Windows PSAPI `PeakWorkingSetSize` 测单独测试进程，含夹具构造，不能据此比较不同夹具的内存效率。另测联合窗口与完整重建的 MGB 字节一致、命名选区映射，以及窗口外其他节点的穿透和间隙不足在预演与提交时均回滚。

## 装配

| 外围实例 | 穷举 ms | 建索引并查最近间隙 ms | 缓存查询 ms | 窄相位对数 |
|---:|---:|---:|---:|---:|
| 32 | 8.181 | 0.925 | 0.180 | 1 |
| 256 | 57.986 | 9.475 | 0.209 | 1 |
| 4096 | 855.041 | 91.153 | 0.246 | 1 |

固定目标对一批镜像、非均匀缩放的共享单三角形实例查询，最近对象位于输入末尾。基准对照逐实例建树并精确测距，索引版结果与穷举定点数完全相同，约 2 mm。4096 例进程峰值 23,171,072 字节。另测元数据包围盒失真、位置覆盖、接触距离为零后仍发现穿透与包含，以及未授权材质单侧拆边。原生 64 部件连续装配保留 63 个相邻接触和 1 个远端显式间隙断言，错误间隙与相交均拒绝。以上不是 4096 个复杂实体全对全同时重建的耗时；大量重叠包围盒仍需精确检测。

## 复验命令

```powershell
$env:MANDREL_FILLET_CORNER = 'target/new-corner-gallery'
cargo test --locked -p mandrel --features hardware-tests --bin mandrel --test fillet_protocol --test studio --test universal_solver --test universal_quality --no-fail-fast -- fillet_ normalized_rows_round_once published_examples_are_accepted_by_the_command_parser opposing_frames_match actual_mesh_checks bounds_warn linear_circular mirrored_tight rebuild_pose_review_and_collision folding_morph_self_collision nonlinear_distance coincident_shells contract_without_grade preserve_shared_skinned_scene mcp_topology_and_rollback remove_interior_preserves_survivors rebuild_transaction_and_lock_guards --test-threads=1 --nocapture
cargo test --locked -p mandrel --features hardware-tests --no-fail-fast --test operation_support --test universal_workflow --test universal_stack --test universal_heal --test universal_asset --test game_collision
foreach ($case in 'fillet_window_multi_million','fillet_assembly_large','fillet_window_million') {
  cargo test --locked -p mandrel --features hardware-tests --bin mandrel -- $case --ignored --nocapture --test-threads=1
}
mandrel studio acceptance/fillet/assembly/corner.json
mandrel studio acceptance/fillet/assembly/sphere.json
```

第一组 92 个单测、10 个集成测试通过；第二组 36 项通过。三项显式规模测试直接调用同次 Cargo 生成的单测可执行文件，各通过一次。共 141 项，不重复计算补充硬件回读。输出目录必须全新，复验前清除其他历史 `MANDREL_FILLET_*` 输出变量。
