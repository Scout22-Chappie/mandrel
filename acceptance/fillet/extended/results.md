# 0.7.3 · 圆角扩展验收

Windows x64、Intel Core i7-6800K @ 3.40 GHz、rustc 1.101.0、Cargo test profile，单线程分项计时。所有输入均为项目内定点程序化夹具。

## 连通百万面网格

同一图元的支撑平面延展成三角网格，和圆角共用边。将目标圆角放在顶点与面流末端；22 个选中点不含其余平面，`scope:local`，`local_margin_mm:1`。测试不是对预先裁切的文件计时。冷启动包含从已有选区和完整 MGB 建立窗口、检测和返回结果，不包含夹具生成和打开文件。后续操作复用同一修订的窗口，修复和重建各自从同一输入开始。

| 顶点 | 面 | 窗口面数 | 首次检测 ms | 同修订检测 ms | 保拓扑修复 ms | 局部重建 ms |
|---:|---:|---:|---:|---:|---:|---:|
| 101 | 148 | 38 | 14.345 | 2.446 | 94.309 | 110.276 |
| 2165 | 4116 | 38 | 15.610 | 2.862 | 95.072 | 108.441 |
| 501521 | 1000020 | 38 | 413.692 | 2.884 | 92.962 | 116.915 |

百万面单测进程 `GetProcessMemoryInfo.PeakWorkingSetSize` 为 202,801,152 字节，含夹具构造、测试框架和独立重建副本。修复只写入偏移后的源索引 `base+5`，未替换索引流；重建新增 10 点，逐个检查其解析半径，且前 1,000,000 面索引完全相同。另有未选中且不连通的遮挡三角形，位于修复目标上，实际拒绝 `fillet_self_intersection` 并回滚。变换、蒙皮、Morph 样件对照局部与普通修复的完整 MGB 字节相同。

几何及 UV 窗口首次筛选仍需读取源数据，换面时需写回全局索引流。此表不是全图元识别、全局厚度、复杂装配、全文件保存或所有百万面拓扑的吞吐保证。一次测量而非统计分位数。

## 与前版同夹具对比

沿用 [0.7.2](../results.md) 的 `fillet_local_cost`。8 段横截面，2/8/32 纵向站，时间单位 µs。此处测的是直接求解，不享受 `scope:local` 的跨命令缓存。`inspect_defects` 含自交及其余缺陷检测；独立行传递以 UV、骨骼、Morph 夹具执行。

| 面 | 前版识别 | 本版识别 | 截面求解 | 重建 | inspect_defects | 行传递 |
|---:|---:|---:|---:|---:|---:|---:|
| 20 | 22701 | 10177 | 737 | 341 | 3605 | 97 |
| 140 | 163230 | 54574 | 2670 | 1841 | 93743 | 324 |
| 620 | 701417 | 206435 | 10322 | 9256 | 460438 | 1284 |

识别降耗明显，620 面夹具的缺陷检测仍比识别慢，不声称所有步骤同比加速。

## 曲面、缺轨和材质缝

- 有符号支撑曲率 +0.2/mm 和 −0.4/mm 的独立圆柱样件，用两种步长的割线外推验证过渡曲率，误差低于 0.001/mm。另测 Studio 从输入自动检测到 G2 提交、扭转支撑、不同站距、周期接缝、混合二阶导数和奇异拒绝。证明对象是拟合支撑放样的公共二阶边界数据，5×5 采样检查每跨正则性，不是任意 CAD 曲面或离散三角网格的全局无奇点证明。
- [缺轨实例](bridge.json)：两面退距不同，且一侧多一个布尔切分点。缺少半径证据时拒绝；显式 R5 后恢复交界，新增 24 点、27 面。另测两处幸存圆弧样本反推半径、移除指定碎片和拒绝不完整切除。
- [联合实例](joint.json)：同一节点两个材质图元，UV、权重、关节、Morph 各有独立行。联合重建新增 24 点，移除 32 面并新增 64 面；逐图元重载核对已有属性字节、材料、权重和新插值行。两方向接缝均测试，横向切分时新增 32 点。锁定任一必要副本、缺少变形许可或合计预算不足时不提交。另测跨材质 G2 法线。
- 两个 JSON 均由当前 CLI 实跑，`committed:true`、`asset_fidelity.strict_ok:true`。G0、解析 G1 误差为 0，无新增自交、翻转、非流形或退化三角形；都是开放曲面，不报告实体体积。

| 场景 | 最大径向误差 mm | 弦高 mm | 物理 GPU 报告 |
|---|---:|---:|---|
| 平面丢轨 | 9.43e−37 | 0.00912223 | [完整测量](bridge/report.json) |
| 跨材质重建 | 1.82e−36 | 0.00602272 | [完整测量](joint/report.json) |

NVIDIA GeForce GTX 1050 Ti，D3D11 FL 11_0，Debug Layer 开启，384×384。两次输出 40 张 PNG 逐字节一致。缺轨前只有两块残面，未生成不存在的曲率、半径、法线偏差与位移热图，报告标记 `absent_source_profile`。修复后的热图按该组实测最大值归一化，缺轨样件红色也仅表示约 10⁻³⁶ mm 的定点误差。新增点到最近原接触点的距离不是已有点位移。

| 观察 | 修复前 | 修复后 |
|---|---|---|
| 缺轨线框 | [残片](bridge/before_wireframe.png) | [封接](bridge/after_wireframe.png) |
| 缺轨金属反射 | [残片](bridge/before_metal.png) | [过渡](bridge/after_metal.png) |
| 材质缝斑马纹 | [局部偏折](joint/before_zebra.png) | [修复](joint/after_zebra.png) |
| 材质缝径向误差 | [鼓包](joint/before_radius_error.png) | [修复](joint/after_radius_error.png) |

## 复现

```powershell
$env:MANDREL_FILLET_SPECIAL = 'target/fresh-fillet-special'
cargo test --locked -p mandrel --features hardware-tests --bin mandrel --test fillet_protocol --no-fail-fast -- fillet_ published_examples_are_accepted_by_the_command_parser --test-threads=1 --nocapture
cargo test --locked -p mandrel --features hardware-tests --no-fail-fast --test operation_support --test universal_workflow --test universal_stack --test universal_heal --test universal_asset --test game_collision
cargo test --locked -p mandrel --features hardware-tests --bin mandrel -- fillet_window_million --ignored --nocapture --test-threads=1
mandrel studio acceptance/fillet/extended/bridge.json
mandrel studio acceptance/fillet/extended/joint.json
```

首组 71 单测和 1 个 CLI/MCP 测试通过；第二组 36 项通过。百万面测试默认不进入常规回归，本次单独执行 Cargo 生成的测试二进制 `fillet_window_million --ignored --nocapture --test-threads=1` 并用 Windows PSAPI 取峰值，通过 1 项。合计 109 项，不计重复回读。`MANDREL_FILLET_SPECIAL` 需用新目录，若已设置旧的 `MANDREL_FILLET_OUTPUT` 也须改为未使用的路径或取消该变量。
