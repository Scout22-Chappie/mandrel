# Mandrel 0.6.1 与 0.6.2 配对性能测试

[performance.py](performance.py) 只通过公开 CLI、MCP 和 Studio 操作两个已构建的程序。测试方法已实现（`implemented`）。**本页不列未运行的耗时或资源数字。** 完整规模与物理显卡结果以对应运行的 `report.json` 为准，没有报告的项目为 `not_verified`。不能把快速模式的时间外推到大场景。

## 运行

Windows x64、Python 3.11 以上，仅用标准库。从仓库根目录运行，提供两个版本的主程序，不是 `mandrel-integer.exe`。应使用同一机器、工具链和构建配置，先单独保留基线，避免重编后覆盖。脚本核对 `--version`，并在运行前后核对程序 SHA-256。每次使用新的输出目录。

```powershell
$old = Read-Host '0.6.1 mandrel.exe 的完整路径'
$new = (Resolve-Path target/release/mandrel.exe).Path
$run = "target/universal-perf-$([guid]::NewGuid().ToString('N'))"
python -B acceptance/universal/performance.py $old $new "$run-quick" --quick
python -B acceptance/universal/performance.py $old $new "$run-cpu" --n 3
python -B acceptance/universal/performance.py $old $new "$run-hardware" --gpu --n 3
```

- `--quick` 是仅 CPU 的小规模流程测试：96 个三角形、4 个独立对象、64² 贴图，各一组。不能与 `--gpu` 同用。
- 默认执行全部七组 CPU 工作负载。`--n` 默认 1，表示每组每个版本各运行一次。为减少顺序偏差，组间和轮间交替先运行的版本。单次观测不能证明性能改善。
- `--gpu` 在七组 CPU 操作之外执行物理显卡测试。需要 D3D 硬件、着色器模型 6 及 Windows SDK x64 DXC（可用 `MANDREL_DXC` 指定）。拒绝软件适配器和空画面；不自动退到 WARP。每个样本使用独立的 Mandrel 着色器缓存，不清理驱动或系统缓存。
- 保留输入、中间文件、日志、导出和重放资产。完整测试中百万面 MGB 和 4K 贴图会占用大量内存与磁盘，请为每轮另留空间。

## 负载和计时边界

| 组 | 完整规模 | 创建与物化 |
|---|---|---|
| 三角形 | 10,000 / 100,000 / 1,000,000 | `new` 创建原生球面，分别为 100×51、250×201、10 个 250×201（经向分段 × 纬向区间），随后 `export --without-maps`。百万面为全场总数，不是单一图元。 |
| 对象 | 100 / 1,000 | `new` 创建网格排列的独立盒体，每个 12 面，随后原生导出。不是共享实例。 |
| 纹理 | 2048² / 4096² | 由固定种子生成同尺寸 RGB 测试输入。MCP `exchange` 将 24 位 BMP 转成 PNG，再把引用该图的 OBJ/MTL 二面片转成内嵌图片的 MGB。即使没有显卡也处理实际像素。 |

`ns` 下为 `perf_counter_ns` 墙钟纳秒，起于写入已编码的 MCP 请求，止于读完一行响应。包括 IPC、服务端编解码和操作涉及的磁盘 I/O；不含启动、`configure`、Python 生成输入、构建请求、解析回复与独立校验。创建、编辑、重放、可选 GPU 阶段分别用新进程；阶段内复用连接。每次调用及响应按原序保存在阶段 `.jsonl`，stderr 在同名 `.log`。

| 字段 | 含义 |
|---|---|
| `create` / `materialize` | 表中第一步创建与第二步写出 `source.mgb` 的时间，分别计时。 |
| `load` / `query` | Studio `open` 载入 MGB，随后的 `query` 查询首个网格图元的两个顶点。文件刚刚写出，不能视为冷盘读取。 |
| `select` / `local_edit` | `region` 单选顶点 0，随后 `move` 沿世界 Z 轴移动 1 mm。 |
| `undo` / `redo` | 分别计时的单步撤销和重做。检查选中的位置变化、对照顶点不变、撤销恢复、重做与单独编辑一致。 |
| `transaction` | 一次 Studio 事务内顺序执行相同的 `move` 与 `undo`，含两项操作本身；核对两点都已恢复。 |
| `split_minus_batch` | `local_edit + undo - transaction`，有符号。估计拆成两次事务增加的外部开销，含额外往返和缓存影响，可能为负；不是内部克隆时间。两次独立调用间的校验查询不计时。 |
| `session_save` / `replay` | 保存历史；在新连接上用 `session_load` 读取并执行原始命令，其中包括重新打开源文件。 |
| `export` | Studio `save` 写出编辑后的 MGB。计时外检查重放导出逐字节相同，再打开已编辑文件核对位置。 |
| `bake` / `render` | 仅 `--gpu`。在独立原生工程中测首次 512² 等轴视图渲染（含 PNG 写出）。几何组用原始场景；纹理组用同一 PNG 驱动盒体材质图，先单独计时等分辨率硬件烘焙。不是对编辑后 MGB 的 PBR 回读。 |

## 判读报告

`report.json` 在每个样本后更新。`cases.*.spec` 记录实际测试规格。脚本读取源文件与编辑导出的 MGB 活动网格节点和访问器，核对对象数、三角形数；纹理组还检查材质实际绑定的内嵌 PNG 宽高。`samples` 给出原始耗时、路径、位置、文件摘要、适配器和资源数据。`comparison.versions` 按版本给出样本数、最近秩 P50 / P95 与合计；`p50_delta_ns` 为 **0.6.2 减 0.6.1**。只有相同负载、相同设备且产物与采样位置一致的配对才标为 `pass`；不设置性能通过阈值。差异为 `mismatch`，缺少成功样本为 `incomplete`，脚本非零退出。先查该样本的 `error` 和原始响应，再解释时间差。

- `process_peak_bytes` 取 Windows `PeakWorkingSetSize`，每阶段结束时读取。`ram_peak_bytes` 为各串行 Mandrel 进程峰值的最大值，不相加，不含 Python、采样器和系统总提交量。
- 仅物理显卡阶段尝试使用 `nvidia-smi`，每 250 ms 按板卡 UUID 采样总显存占用，原始数据在 `vram.csv`。`board_peak_mib` 是各板卡的采样最大值，含桌面和其他应用，不是本进程专用显存，可能漏掉短峰值；多卡时不能把所有板卡相加。工具不可用或无有效样本时该值为 `null`，见 `vram_status`。
- 未请求 GPU 时不产生 `render` 时间，`render_status` 标明未请求。未测量不按零计；CPU 数据不能证明硬件渲染或显存表现。
