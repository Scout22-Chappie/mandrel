# Mandrel 性能与精度测量

## 0.7.1：单独复测 2K / 4K 纹理传输

0.7.0 的一次测量中，2K 和 4K 的整条硬件传输流程分别比 0.6.2 慢约 4.4% 和 11.2%。要判断差异能否重复出现，先用当时的两个 Release 程序重测，再在同一台机器上比较 0.7.0 和 0.7.1。使用 Windows x64、Python 3.11 以上、同一物理适配器和本地磁盘。两个命令串行执行，各用一个新目录；按下列轮数各预留约 1.5 GiB。也可以直接配对 0.6.2 和 0.7.1。

```powershell
python -B acceptance/universal/performance.py target/mandrel-baseline-062.exe target/mandrel-baseline-070.exe target/texture-062-070 --textures-only --gpu --n 4
python -B acceptance/universal/performance.py target/mandrel-baseline-070.exe target/release/mandrel.exe target/texture-070-071 --textures-only --gpu --n 4
```

`--textures-only` 自带 `--gpu`，默认每档四对，轮换先测版本。每档先用基线程序把种子 131 的 BMP 转成一份共享 PNG，计入 `setup`，不计入样本。每个样本先用独立 MCP 进程做 CPU `exchange` PNG → PNG 对照，再启动另一进程运行 `texture`，按 UNORM8 整图上传、同步读回、另存 PNG。不跑几何、MGB、材质烘焙或渲染。文件缓存不清空，不是冷盘测试。两个进程均启用 `MANDREL_PERF=1`；保留 `control.log`、`gpu.log`、请求和响应 `*.jsonl`。计时写入标准错误，不改变资产或 MCP 响应。

`texture` 固定请求物理硬件。核对请求与实际适配器、名称、厂商与设备 ID、单次传输行数、尺寸、通道、`bit_preserving`、`max_error_q32=0` 及输入、两份输出的 SHA-256。硬件、文件或精度不一致时不得解释为速度提升。`report.json` 中每个 `cases.texture-…` 的 `comparison.status=pass` 表示配对结果一致，不表示更快。

| 观察项 | `samples[].ns` 的含义（宿主墙钟纳秒） |
|---|---|
| `gpu_transfer`、`cpu_png` | 各自的完整 MCP 往返。CPU 对照也含输入指纹、输出发布和协议开销，不能将两项相减当成 GPU 耗时。 |
| `readback`、`outside_readback` | 前者从暂存资源准备至回读完成，后者为 `gpu_transfer` 减去前者。`trace=readback_only` 的旧程序只提供这一层内部计时；没有事件为 `not_verified`，不补零或倒推。 |
| `texture_codec`、`texture_disk` | 前者为 `texture_decode` + `texture_encode`，包括像素展开和收拢；后者为 `texture_read` + `texture_write`，包括文件系统缓存、临时文件写入、`sync_all` 和重命名，不等于磁盘介质服务时间。`exchange_texture_input` 还含输入指纹；`exchange_texture_decode` 和 `exchange_texture_encode` 是 CPU 对照的编解码。 |
| `texture_device`、`texture_allocate`、`texture_release` | 创建设备、创建源纹理和释放设备（含暂存池）。 |
| `texture_pack`、`texture_upload`、`texture_verify_unpack` | CPU 打包、`UpdateSubresource` 提交、回读逐字节比较及解包。提交返回不保证 GPU 完成。 |
| `readback_sync`、`readback_rows` | 均在 `readback` **内部**。前者包括 `CopyResource` 和阻塞式 `Map`，可能等待此前排队的上传；后者为按行复制及 `Unmap`。不能重复相加，也不能当作硬件时间戳。 |
| `texture_report`、`texture_other` | 前者含输入输出指纹；后者为完整往返扣除不重叠的已测阶段，含协议、诊断、未单列的清理等。 |

`comparison.versions[版本].ns` 列出每项的样本数、p50、p95 和总和。`p50_delta_ns` 是两版 p50 之差，`paired_delta_ns` 先按轮计算候选减基线，再统计分位数，两者不一定相同。仅比较双方都有的指标。分位数使用升序第 ⌈p × n⌉ 项；四次时 p95 就是最大值。先看原值、配对方向和波动，再看回读内外和 CPU 对照。旧程序没有的分段只能说明新程序的耗时分布，不能据此断言历史差异的原因。

`video_memory_bytes` 的 `dedicated_peak` 和 `shared_peak` 为 Windows PDH 按进程、适配器 LUID 采样的峰值。适配器无法唯一归属时只保留原始计数器。0.7.1 的 `dxgi_local_usage`、`dxgi_local_budget`、`dxgi_local_headroom` 分别为回读后源纹理和暂存纹理仍在时，实际设备 DXGI 本地段的进程用量、预算与剩余额度（预算减用量）。这是一个时间点，不是峰值。版本汇总中的 `n` 只计有数据的样本。对照同一轮内的同步耗时、可用额度和峰值，不把整卡用量、资源估算或单个快照当成显存换页的证据。

### 0.7.1 本机复测结果

Windows x64 Release，NVIDIA GeForce GTX 1050 Ti。两组各档 4 对、共 32 次物理传输，全部匹配设备、LUID、文件和传输结果，`max_error_q32=0`。[逐样本数据、程序 SHA-256 及分位数](../acceptance/universal/texture-071.json)。表中耗时为毫秒，配对差按同轮相减后取 p50，四次取排序第 2 项。

| 比较 | 尺寸 | 总耗时 p50 基线 → 候选 | 配对总差 | 配对读回差 | 配对读回外差 |
|---|---:|---:|---:|---:|---:|
| 0.6.2 → 0.7.0 | 2048² | 1,150.82 → 1,183.98 | +46.45 | +0.62 | +45.83 |
| 0.6.2 → 0.7.0 | 4096² | 3,683.84 → 3,801.47 | +32.92 | −0.63 | +34.40 |
| 0.7.0 → 0.7.1 | 2048² | 1,129.22 → 1,132.19 | −7.08 | +0.23 | −8.16 |
| 0.7.0 → 0.7.1 | 4096² | 3,977.44 → 3,775.54 | −201.90 | +0.74 | −173.99 |

旧版差异主要在读回之外。4K 历史配对中 0.7.0 的整程有一轮达到 4,568 ms，四对不足以把旧的单次 11.2% 定性为稳定回退。0.7.1 的 4K 整程四轮均快于当轮 0.7.0，2K 有快有慢；本次加入的是计时，不据此宣称优化了 GPU。

| 0.7.1 p50 | PNG 解码 + 编码 | 文件读写 | 建卡 | 打包 | 上传提交 | 同步 | 读回行拷贝 | 核验与解包 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 2048² | 571.21 | 21.14 | 235.26 | 78.99 | 5.32 | 5.66 | 5.02 | 143.51 |
| 4096² | 2,326.65 | 84.31 | 245.52 | 312.91 | 20.95 | 21.34 | 20.88 | 573.29 |

4K 单独编码 p50 为 2,160.72 ms，同轮 CPU 对照的 PNG 编码为 2,089.85 ms。各版 2K / 4K 的进程专用显存峰值 p50 都是 24,895,488 / 75,427,840 字节。0.7.1 的 4K 回读后 DXGI 本地预算尚余 3,494,164,071 字节。未见显存耗尽的迹象；采样不排除短暂压力。旧版没有分开的编解码、建卡或文件计时，不能精确归因历史抖动。

## 0.6.2 → 0.7.0 本机实测

Windows x64 Release，物理 NVIDIA GeForce GTX 1050 Ti。每项每版一次，顺序交替；下表为同一次运行的墙钟毫秒和 Windows 峰值工作集字节，顺序均为 0.6.2 → 0.7.0。测量原值、程序 SHA-256、逐阶段耗时及硬件采样见 [performance-070.json](../acceptance/universal/performance-070.json)。

| 工作量 | CPU 流程 ms | 峰值工作集 B | 物理 GPU 传输流程 ms | 进程专用显存采样峰值 B |
|---|---:|---:|---:|---:|
| 10,000 面 | 6.566 → 6.107 | 10,878,976 → 10,301,440 | 不涉及 | 不涉及 |
| 100,000 面 | 37.888 → 35.607 | 27,045,888 → 22,212,608 | 不涉及 | 不涉及 |
| 1,000,000 面 | 377.621 → 349.759 | 189,349,888 → 141,209,600 | 不涉及 | 不涉及 |
| 100 对象 | 39.123 → 35.911 | 11,620,352 → 11,448,320 | 不涉及 | 不涉及 |
| 1,000 对象 | 532.041 → 310.698 | 32,829,440 → 23,957,504 | 不涉及 | 不涉及 |
| 2048² | 767.172 → 746.571 | 197,959,680 → 197,758,976 | 1,108.739 → 1,157.895 | 24,895,488 → 24,895,488 |
| 4096² | 2,862.537 → 2,837.468 | 688,635,904 → 688,648,192 | 3,645.176 → 4,052.432 | 75,427,840 → 75,427,840 |

7/7 配对通过。保存 MGB 逐字节相同，几何误差 0 mm；两档物理纹理回读 `max_error_q32=0`。百万面峰值工作集本次下降约 25.4%，千对象流程耗时下降约 41.6%。**2K / 4K 传输流程分别慢约 4.4% / 11.2%**；4K 工作集略增。一次结果不能区分调度、驱动同步、编解码和磁盘抖动，不把 CPU 改善外推为 GPU 加速。

## 复现 0.6.2 → 0.7.0

Windows x64、Python 3.11 以上，仅用标准库。先保留同机、相同构建配置的 0.6.2 程序，再生成 0.7.0 Release。运行前关闭其他高负载程序。输出目录必须不存在；保留每个进程的输入、产物、标准错误和逐条 MCP 往返记录。每轮宜预留至少 1.5 GiB 磁盘。

```powershell
python -B acceptance/universal/performance.py target/mandrel-baseline-062.exe target/release/mandrel.exe target/perf-070 --scale --gpu
```

`--scale` 使用下表全部七组真实输入，不是 `--quick` 缩小试跑。`--gpu` 仅为两组纹理增加物理 Direct3D 11 传输；省略时只跑 CPU，不能据此评价显存。无 `--scale` 和 `--textures-only` 时保留[历史 0.6.1 / 0.6.2 编辑与重放测试](../acceptance/universal/performance.md)。各模式的耗时不能混比。

运行后读取 `target/perf-070/report.json`。归档位置约定为 `acceptance/universal/performance-070.json`；未生成报告的测量记作 `not_verified`。可用以下方式列出每组两版的 CPU 总纳秒、各阶段工作集最大值（字节）与配对结果：

```powershell
$r = Get-Content -Raw target/perf-070/report.json | ConvertFrom-Json
foreach ($case in $r.cases.PSObject.Properties) {
  $p = $case.Value.comparison
  foreach ($v in $p.versions.PSObject.Properties) {
    [pscustomobject]@{ case = $case.Name; version = $v.Name; cpu_ns = $v.Value.ns.cpu_total.p50;
      transfer_ns = $v.Value.ns.gpu_transfer.p50; peak_bytes = $v.Value.ram_peak_bytes; result = $p.status }
  }
}
```

## 负载和验收

| 负载 | 实际数据和检查 |
|---|---|
| 10,000 / 100,000 / 1,000,000 三角形 | 脚本按 MGB 定点格式构造 100×50、250×200、1000×500 格的起伏曲面。每格两面，全场一个带索引的图元。百万面包含 501,501 个位置和 3,000,000 个索引。Studio `query` 带面号，走完整位置及索引解码，核对总数、首尾面索引、首中末三个点的世界毫米坐标。不是用单点查询推算全网格时间。 |
| 100 / 1,000 对象 | 每个节点有独立网格、位置和索引流，每个网格 25 点、32 面。每十个网格节点组成一棵两层树。`scene_query` 分页读取全部世界矩阵和几何指标，锁定修订，核对每个节点的绑定、平移、包围盒、点面数及退化面数。 |
| 2048² / 4096² 纹理 | 种子 131 生成 24 位 RGB 测试图，实际转换 BMP → PNG，经 OBJ/MTL 材质绑定写入二面片 MGB，按活动图元和实际绑定核对内嵌 PNG 尺寸和完整字节。可选 `texture` 硬件作业将同一张 PNG 作为 UNORM8 上传、读回并另存，核对物理适配器、通道数、尺寸、位保留、误差及重编码文件。不是材质图烘焙或渲染帧率测试。 |

全部组用 `open` 打开、查询后用 `save` 原样保存。保存必须没有写入补丁，`byte_identical` 必须为真，且源文件与输出须逐字节相同并匹配原始 SHA-256；这才报告整个 MGB 保存前后的 `geometry.max_error_mm = 0`。几何组另以整数公式对照回传的网格点或全部对象的原点和边界。这不是简化误差、拓扑编辑精度或交换到 binary32 的舍入误差。跨版本及各重复样本还须匹配文件摘要、查询证据、设备和传输结果。`mismatch` 表示结果不一致，`incomplete` 表示样本不足或执行失败，均非零退出。没有性能通过阈值。

## 判读报告

- `--n` 是每组的独立配对轮数，默认 1。组间和轮间交替先测的版本；程序运行前后核对版本与二进制摘要。单次观测会受磁盘缓存、系统调度及设备状态影响，不能证明统计上的加速。
- `samples[].ns` 为写入已编码 MCP 请求至读完对应响应的墙钟纳秒，包括 IPC、服务端编解码及命令涉及的 I/O，不含进程启动、配置、Python 造数、回包解析和独立比对。`cpu_total` 为 `load`、`scan`、`save` 的和，纹理组再加 `convert`、`embed`；`scan` 在对象组为全部页面调用之和。`gpu_transfer` 单列，含 PNG 读写、建卡与 CPU/GPU 同步，不是纯 GPU 时间。`comparison.p50_delta_ns` 为候选减基线，负数表示本次较快。
- `process_peak_bytes` 是 Windows `PeakWorkingSetSize`，分别统计转换、场景读写和可选硬件作业。`ram_peak_bytes` 为各串行子进程最大值，不含 Python 客户端或系统总提交量。比较 CPU 读写内存时单独查看 `read`。
- `gpu_process_memory.counters` 通过 Windows PDH 按进程 PID 和适配器实例采样 `GPU Process Memory`。`Dedicated Usage` 与 `Shared Usage` 分列，单位字节，采样间隔约 50 ms。`board_peak_mib` 来自可用的 `nvidia-smi` 每 250 ms 按 UUID 采样的整卡已用 MiB，含桌面及其他程序，不是本进程独占。采样都可能漏掉短峰；无数据时查看状态或错误，不填零。`transfer.gpu.estimated_bytes` 是纹理与暂存行的估算，不是实测显存。

## 改进范围

- MGB 无改动保存不再克隆场景描述和临时二进制区。局部修改只暂存新增流，最终写入时保留原二进制区的对齐、索引和未改数据；没有编号压紧时不建立全顶点映射。
- 同一源场景重复查询世界变换时复用父子索引，节点层级编辑产生新源后重建。姿态求值使用当前动画节点，不套用旧变换。无旋转、缩放的节点直接按平移处理。
- 以上配对测量覆盖静态 CPU 全图元读取、层级分页和无修改保存。局部改写路径另以带填充和多流修改的定向测试约束。未用这些测量替代增删拓扑、蒙皮、完整事务重放、PBR 烘焙或跨设备验证。
