# 已有网格圆角 · 0.7.2 定向验收

2027-01-02，Windows x64，Core i7-6800K @ 3.40 GHz，rustc 1.101.0，Cargo test profile（opt-level 1，LTO off）。以下只覆盖列出的原生程序化夹具。输入尺寸为世界毫米，不是屏幕像素。见[调用说明](../../docs/FILLET_REPAIR.md)。

## 复现

```powershell
$env:MANDREL_FILLET_OUTPUT = 'target/fillet-fresh-gpu'
$env:MANDREL_FILLET_FIXTURE = 'target/fillet-fresh.mgb'
cargo test --locked -p mandrel --features hardware-tests --bin mandrel --test fillet_protocol --no-fail-fast -- fillet_ published_examples_are_accepted_by_the_command_parser --nocapture
cargo test --locked -p mandrel --features hardware-tests --test universal_heal --test universal_workflow --test operation_support --test universal_stack
mandrel studio acceptance/fillet/repair.json
mandrel studio acceptance/fillet/rejected.json
```

图像目录需使用新路径，已存在的同名文件不会覆盖。最后一条命令应失败。最终第一组 50 单元测试 + 1 CLI/MCP 测试通过；第二组 8 + 5 + 5 + 7 通过。未跑全仓回归或软件适配器。`capabilities` 和 `list_operations 0 256` 实测均列出 11 项，Studio 共 137 项。

## 解析真值

`fillet_precision_and_history` 从解析四分之一圆柱及两片切平面开始，在首排中点注入 0.5% 半径偏移。检查写回的所有圆弧边端点 `|hypot(x,y)−R|` 和边中点 `R−hypot(x,y)`，不使用返回的中心或拟合半径。以下是 MGB 定点计算，不代表外部格式有同等精度。

| R (mm) | 原段数 | 最大径向误差 (mm) | 最大弦高 (mm) |
|---:|---:|---:|---:|
| 0.1 | 8 | 1.45e−36 | 0.00048153 |
| 1 | 8 | 1.35e−36 | 0.00481527 |
| 5 | 16 | 2.65e−36 | 0.00602272 |
| 20 | 32 | 2.27e−36 | 0.00602363 |

识别另测以上半径与 30/45/60/90/120/150° 的组合、正反绕向、内孔/外沿、分裂属性行、缺面、重复面、曲线与变径。联合角点、不同半径退距、四路不可解、G2 冲突、变径导数、非平面补片等包含直接内核测试；不能将这些用例等同于对任意布尔残片的端到端识别。

[repair.json](repair.json) 读取 [strip.mgb](strip.mgb)（22 点、20 面），自动预演选择 `project_to_arc`，保持拓扑修复移动 1 点。撤销后在原网格上重建 8 → 13 段；新增 10 点，移除 0 点，移动 14 点，最大位移 0.307628 mm 以内，替换 16 面为 26 面。重建后最大径向误差 1.04e−36 mm、截面弦高 0.00912223 mm、G0 及解析 G1 误差为 0，离散端弦误差 3.46154°。无翻面、退化、非流形边、重复面或自交，`asset_fidelity.strict_ok=true`。原件为开放曲面，外轮廓随分段变化；体积未定义。[rejected.json](rejected.json) 限制为 8 段，实际返回 `fillet_precision_exceeded`、`min_required_segments:13`、`session_rolled_back`。

带属性测试单独执行：镜像且非均匀缩放的蒙皮和 Morph 样件，保持拓扑时 UV、权重和目标 POSITION 改写行均为 0，材质未变。未许可的变形拓扑修改回滚。重建样件重载后检查 UV、Morph、两个关节和归一化整数权重；另测硬边、封盖、接缝和切线手性冲突。这不认证任意动画帧。

## 物理显卡回读

[完整报告](gpu/report.json) · NVIDIA GeForce GTX 1050 Ti，D3D11 FL 11_0，Debug Layer 开启，`requested=actual=hardware`。`fillet_hardware_comparison` 用 R5、16 段、5 个纵向站、0.1 mm 局部鼓包，512×512 RGBA，解码每张 PNG 对照 GPU 回读指纹。两次最终渲染 22 张 PNG 逐字节一致。

| 诊断 | 修复前 | 修复后 |
|---|---|---|
| 整体 | [图](gpu/before_full.png) | [图](gpu/after_full.png) |
| 微距 | [图](gpu/before_macro.png) | [图](gpu/after_macro.png) |
| 线框 | [图](gpu/before_wireframe.png) | [图](gpu/after_wireframe.png) |
| 世界法线 | [图](gpu/before_world_normal.png) | [图](gpu/after_world_normal.png) |
| 截面曲率 | [图](gpu/before_curvature.png) | [图](gpu/after_curvature.png) |
| Zebra | [图](gpu/before_zebra.png) | [图](gpu/after_zebra.png) |
| 金属 | [图](gpu/before_metal.png) | [图](gpu/after_metal.png) |
| 半径误差 | [图](gpu/before_radius_error.png) | [图](gpu/after_radius_error.png) |
| 位移 | [图](gpu/before_displacement.png) | [图](gpu/after_displacement.png) |
| 法线偏差 | [图](gpu/before_normal_deviation.png) | [图](gpu/after_normal_deviation.png) |
| 剖面 | [图](gpu/before_section.png) | [图](gpu/after_section.png) |

仅移动 1 点，面积变化 −0.0748393 mm²。径向最大误差从 0.1 降至 2.336e−36 mm；RMS 从 0.0108465 mm 降至定点平方分辨率以下（报告 0）。G0、解析 G1 为 0，端弦 2.8125°，弦高 0.00602272 mm；平面连接处曲率跳变 0.2/mm，**不是 G2**。观察到修复后误差热区消失，局部曲率条带恢复均匀，斑马纹和高反射条带未见新的中断；线框仍是相同分段。此样件没有交汇、遮挡装配或投影阴影，不据此判断复杂角点夹痕和阴影。

## 局部成本

单线程单次 `fillet_local_cost --nocapture --test-threads=1`，同一测试进程三种输入，Windows PSAPI `GetProcessMemoryInfo.PeakWorkingSetSize` 为 13,832,192 字节（包含测试框架，非单个操作的分配量）。时间单位 µs；`inspect_defects` 包含自交和其余网格诊断。重建计时含基础行传递；另在同拓扑含蒙皮、UV、Morph 的样件上对新增行单独运行传递。`写入` 是补片位置行数，非位移阈值统计。

| 顶点/面 | 识别 | 目标截面求解及采样 | 重建 | 缺陷检测 | 含属性传递 | 写入/新增点/补片面 |
|---|---:|---:|---:|---:|---:|---|
| 22/20 | 22701 | 845 | 645 | 4270 | 154 | 16/10/26 |
| 88/140 | 163230 | 2648 | 2026 | 95188 | 354 | 64/40/182 |
| 352/620 | 701417 | 10306 | 9713 | 473645 | 1377 | 256/160/806 |

仅为缩比样本；不能外推百万面吞吐。选区约束写入而不裁剪所有读取；邻接、接触及全图元审计仍有随输入规模增加的成本。未做大规模常驻缓存、跨候选 BVH 增量更新或多显卡对照。
