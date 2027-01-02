# Mandrel 0.5.2 构建与引擎性能实测

以下 ThinLTO 和配套 PGO 数据属于 0.5.2 的历史实验。当前构建脚本已移除 ThinLTO 候选，PGO 也不再启用 ThinLTO。现行配置见[增量构建验证](incremental.md)。

## 发布构建

以缩短构建时间为选择依据。默认命令仍为 `cargo build --release --locked`。仅在 Mandrel 包上设 32 个代码生成单元和增量编译，保留三级优化、通用 x64 和原有 panic 策略。无需 PGO 文件、AVX2 或本机专用工具链。单单元配置保留在 `reference`。CI 先检查普通发布版的独立整数 PE，再保留原单单元 IR、PE、oracle 和回放流程。

2026-12-31 至 2027-01-01 在 Windows 11 Pro 26300、i7-6800K 6 核 12 线程、16,992,116,736 字节 RAM、GTX 1050 Ti 4096 MiB、驱动 582.78 上测得。工具链为 Rust 1.101.0 4fe83d837、LLVM 23.1.8、x86_64-pc-windows-msvc、SDK 10.0.26100.0、DXC 及两配套 DLL 1.9.2602.17。测试均使用物理 GPU，未执行 WARP。工作区基于 ab61aeb74af13bf2bdc58ef818721e0519c5d8a8，已包含未提交的 0.5.1 RGBA、EXR、材质和配置改动。冻结在本机 tmp/perf-baseline，摘要清单 tmp/perf-input.csv。原本机程序与当时 218 项构建清单逐一核对一致。无用户文件回退。

下表是同轮优化后代码在依赖已构建条件下，主程序独立重编的单次 Cargo 耗时，不含测试、验收、全新依赖构建和 PGO 训练时间。各候选串行执行。热渲染为各构建运行相同 5 次 MCP 作业的 P50。单次构建差异不证明统计显著性。

| 配置 | 编译秒 | 主程序字节 | 热渲染 ms | 主程序反汇编命中 |
|---|---:|---:|---:|---:|
| 原发布配置，1 单元 | 475 | 29191680 | 43.34 | 348 |
| 8 单元 | 135 | 29857280 | 41.76 | 350 |
| 16 单元 | 136 | 29993472 | 未测 | 350 |
| 32 单元，关闭增量 | 131 | 30093312 | 未测 | 350 |
| **32 单元，开启增量，首次** | **136** | **30709760** | **41.53** | **350** |
| 1 单元，AVX2 | 477 | 28471808 | 41.08 | 348 |
| 1 单元，AVX2 + ThinLTO | 579 | 28741120 | 41.57 | 348 |
| AVX2 + ThinLTO + PGO | 635 插桩，484 使用 | 25642496 | 42.04 | 329 |

默认首次主程序构建缩短 71.4%。修改内嵌技能文本后重新构建用时 77.898 秒，完整无改动构建 0.331 秒，两者均为进程墙钟。开启增量的首次构建比关闭增量多 5 秒，会增加磁盘占用。整数程序普通构建从 41.21 秒降至 13.08 秒。未推算两程序并发构建总耗时。

原命令 `cargo rustc --release --locked --bin mandrel -- -Ccodegen-units=8` 等在切换默认配置前执行。现在可用下列命令重建控制组。首次使用新目录会构建依赖，比较时需复用相同依赖。严禁将无改动命中当作重编。

```powershell
cargo build --profile reference --locked --bin mandrel
cargo build --locked --release --bin mandrel
cargo build --locked --release --bin mandrel-integer
cargo build --locked --release
cargo rustc --locked --profile reference -p mandrel --bin mandrel -- -Ccodegen-units=32
```

## 同参数前后配对

原本机二进制 tmp/perf-baseline/mandrel.exe 与 tmp/perf-native.exe 均使用 `cargo native`，仅主包启用 target-cpu=native、opt-level=1 和行号表，保留断言和 Debug Layer。后者早于嵌入技能说明更新，功能源码与交付相同。最终默认 Release 又独立运行相同作业。下表时间单位为毫秒，每格列 P50 / P95，单次项只列原值。P50、P95 用最近秩。冷指空 Mandrel 着色器目录，未清除操作系统、驱动、杀毒软件缓存。两次前后作业先后进行，首启和首次烘焙存在外部波动。

| 作业 | 次数 | 优化前 | 优化后 |
|---|---:|---:|---:|
| 首次进程 --version | 1 | 2762.73 | 3565.88 |
| 后续新进程 --version | 9 | 30.86 / 31.78 | 31.66 / 32.66 |
| 倒角 inspect | 10 | 105.40 / 116.52 | 84.53 / 87.64 |
| 细分 inspect | 10 | 50.68 / 62.27 | 48.07 / 52.25 |
| 参数曲面 inspect | 10 | 61.16 / 71.95 | 51.50 / 55.74 |
| 布尔并集 inspect | 10 | 57.93 / 67.52 | 49.78 / 55.65 |
| FFD inspect | 10 | 120.96 / 127.93 | 96.52 / 102.36 |
| 拓扑编辑 inspect | 10 | 69.03 / 76.32 | 55.76 / 59.21 |
| MCP 首次加载三零件 | 1 | 190.54 | 134.95 |
| MCP inspect | 10 | 2.19 / 2.33 | 1.31 / 1.40 |
| 单件平移 | 10 | 165.52 / 170.04 | 82.70 / 85.11 |
| 单件改形 | 10 | 165.73 / 166.84 | 83.54 / 84.21 |
| 最近距离 | 10 | 9.95 / 10.50 | 2.45 / 9.56 |
| MGB 导出 | 10 | 5.70 / 6.53 | 4.42 / 4.80 |
| 材质图节点 | 10 | 4.50 / 4.82 | 0.73 / 0.99 |
| 撤销 | 1 | 4.55 | 0.81 |
| 256² 首次烘焙 | 1 | 18723.09 | 9807.49 |
| 同图集复用 | 10 | 432.65 / 442.66 | 5.48 / 11.98 |
| 首张 96² 着色图 | 1 | 16884.09 | 10715.97 |
| 正面、等轴、右视热切换 | 5 | 15758.48 / 15929.75 | 46.22 / 48.31 |
| 重开进程首张图 | 1 | 17026.09 | 4430.42 |

三条连接合计 83 次请求的墙钟之和从 139.687 秒降至 27.027 秒。计时从写请求到读完单行响应，含 stdio，不含客户端后续解析、语言模型决策或人工时间。第一次移动和改形包含重复赋值。几何 inspect 含进程启动和整个求值。各次原始值见本机 tmp/performance-results.json 和各目录 report.json。三进程工作集峰值字节分别从 14426112、897998848、876867584 变为 16044032、887341056、413708288。未计 DXC 子进程。nvidia-smi 每 250 ms 采整卡显存，峰值 1304 → 1344 MiB，包含其他程序，不能证明独占显存降低。

## 调用链与边界

- 原渲染器和烘焙入口每次创建 D3D12 设备和队列。现在在主线程作用域按请求适配器与 DXGI 工厂有效性共享单个设备、桥、队列、灯光和查找表。作用域结束主动清理，MCP 失败后丢弃上下文。按确切字节复用最多 8 个 PSO 和 16 个 DXBC 计算着色器，按完整顶点相等复用上一份不超过 32 MiB 的顶点流。最多保留 4 个 staging 纹理，估算上限 64 MiB。命令分配器、堆、列表和递增栅栏在完成且交还所有纹理后才可重用。仍同步等待，未尝试无栅栏复用或异步读取。
- Shader 键使用 Windows CNG SHA-256，覆盖拼装后的全部源、入口、编译和审计实现文件、实际编译器及 DLL 内容。内存只保存已审核不可变字节，最多 64 条、32 MiB。磁盘最多 256 MiB，单项 8 MiB，分条文件锁去重，临时文件同步后改名发布，读入核对键、摘要并反汇编重审。默认目录为 %LOCALAPPDATA%/Mandrel/shaders，自定义 MANDREL_SHADER_CACHE 应使用可信的专用目录。摘要检测损坏，不能认证恶意写入者。无配套 DLL 的自定义编译器沿用原有编译检查，明确不缓存。更换输入或实现自动失效，也可切换空目录。
- 原 MCP 每条指令都展开 JSON。现在无外部输入的只读查询直接借用场景，含脚本、导入或图片的项目仍重新核对依赖。文档历史与检查点共享 Rc，写入候选才复制。Studio 和 MCP 使用相同部件求值。原装配有向无环图仍先解析锚点和绑定，纯形状按完整绑定输入和加工标记复用局部网格，最多 128 项、64 MiB 主数据。世界矩阵不变的未加工件可复用检查结果。版本、世界矩阵、顺序、所有者、图集域、配置和局部标记均匹配才复用上一次 UV，限 128 件、65536 面。全量路径继续用于对照。布料、毛发、装配路由、跨件面板、外部资产等走保守求值。局部变化仍可能全局重排 UV，未实现通用逐顶点脏区和骨骼增量。
- 近距和射线查询原先逐请求建树。现在比较完整坐标、索引、变换与奇偶，最多保留 16 棵、64 MiB 主数据。改变的对象重建，未做局部 refit。接触检查延迟创建所需的树，烘焙 BVH 按顶点变换一次。布尔耳切按中位分割树同序遍历，保留等号。CDT 沿用凸包字典序，用 X 区间和包围盒排除不可能交叉的线段。UV 每面归一化一次，FFD 的 2–8 阶权重改用固定数组。
- 烘焙现在一次计算局部资源键和全场键，复用清单与已验证通道。原有 rotate/XOR 的固定后缀按分配律预计算，源文件变化仍使键失效。局部 AO 独立图集按原依赖重用，线性图集仍要求完整修订匹配，证据模式强制实算。新事务重新验证文件。没有实现跨事务永久解码缓存、任意范围贴图局部更新或并行 PNG 写入。
- 整数除数 d 的原始分母是 d×2¹²⁸。约分后按绝对值加 floor(d/2) 再整除，奇数 d 缺少的半单位不能改变商，偏置后小于 2²⁵⁶。符号最后恢复。其他除法保留 I512。行列式仅在原始坐标绝对值小于 2²⁵³ 时使用 I512，此时差小于 2²⁵⁴、乘积小于 2⁵⁰⁸、两项相减小于 2⁵⁰⁹。其他输入仍执行 I1024。INVALID 优先于零和单位元。随机和边界直接与完整公式对比。21 轮每轮 10000 次整除，参考 P50/P95 为 6.53/6.70 ms，优化后 3.59/3.72 ms。16 位 PNG 字节序按整块运行时检测 AVX2，非整块和其他机器走通用路径。未使用近似倒数或改动取整。灯棚按独立行切分，保留灯板顺序，1024×512 单线程 10.46 秒、六线程 2.32 秒，完整像素相同。

## 诊断与发布限制

在独立的 tmp/perf-trace 作业中，MANDREL_PERF=1 将事件写入 stderr。CPU 路径为宿主墙钟，包含等待的事件不能与嵌套计时相加。D3D12 直接队列时间戳仅包围 Dispatch，未覆盖全部 D3D11 操作。下表的时长均为毫秒，未对旧代码倒推内部时长。

| 事件 | 次数 | P50 | P95 |
|---|---:|---:|---:|
| 解析与输入展开 | 95 | 0.117 | 0.146 |
| BVH 构建 | 12 | 0.230 | 5.759 |
| BVH 查询 | 10 | 2.288 | 2.433 |
| CDT，定向单测另计 | 29 | 0.580 | 6.232 |
| UV | 81 | 8.592 | 80.755 |
| 细分 | 10 | 4.423 | 4.894 |
| 布尔 | 10 | 11.671 | 11.787 |
| FFD | 10 | 10.568 | 11.044 |
| D3D 初始化 | 2 | 461.701 | 470.948 |
| 缓存未命中的编译及审计 | 6 | 284.853 | 7915.322 |
| 上传 | 82 | 0.489 | 0.751 |
| GPU 调度 | 39 | 21.896 | 23.460 |
| 提交和等待 | 39 | 22.259 | 82.983 |
| 回读 | 20 | 1.084 | 5.894 |
| PNG 编码 | 19 | 1.081 | 4.453 |

95 次场景求值含 60 次独立 CLI 和 35 次 MCP 加载、编辑或撤销，7 次相机出图没有重建场景。局部几何命中 71 次、检查 54 次、UV 14 次、查询树 18 次。两个使用 GPU 的 MCP 进程各初始化一次，设备复用 16 次。19 次编译请求中首次编译 6 次，内存命中 10 次、磁盘命中 3 次。5 次热视角切换均复用顶点、DXIL 和 DXBC 管线。命令池复用 37 次，staging 命中 14 次，图集复用 10 次。静态作业没有实际蒙皮负载，未把空调用当作蒙皮实测。

### 编译器与审计

相同 24 件实体旋转候选顺序，预热一轮后各 20 轮，逐字节比较保存资产。耗时包含新进程。MULX 等为 dumpbin 实际反汇编静态条数。该机器没有 AVX-512 IFMA。未将没有实测优势的 ISA 绑定到默认发布配置。

| 整数候选 | P50 / P95 ms | MULX | VPSHUFB | 独立整数 IR / PE |
|---|---:|---:|---:|---|
| 原 Release | 54.03 / 64.74 | 0 | 4 | 通过 / 通过 |
| AVX2 | 53.38 / 66.91 | 0 | 22 | 通过 / 通过 |
| BMI2 | 53.60 / 75.12 | 140 | 4 | 通过 / 通过 |
| BMI2 + ADX | 53.27 / 71.43 | 140 | 4 | 通过 / 通过 |
| native | 54.00 / 64.40 | 140 | 22 | 通过 / 通过 |
| AVX2 + ThinLTO | 53.70 / 72.17 | 0 | 22 | 主模块通过 / 通过 |
| AVX2 + Fat LTO | 53.54 / 65.70 | 0 | 22 | **失败 20 处** / 通过 |

上述各项 ADCX、ADOX 均为 0。Fat LTO 合并模块含浮点比较和外部解析逻辑，排除该候选，未构建对应完整主程序。ThinLTO 每个库单独产生 IR，原检查作用于唯一的整数程序模块，最终 PE 另行检查。默认独立程序的 32 份 LLVM 单元按原文拼接检查，28 项记录零命中，实际发布 PE 401420 条指令，浮点算术命中 0。初次检查报告的 DXGI 格式引用已经分离到材质模块。EXR 读写共用原始名称与类型头，文件仍按标准携带 float 类型文字，数字位模式按整数处理。

全源码原始扫描仍失败，29 文件 58 行。词元检查 4 文件 7 个 DXGI 格式引用。主程序反汇编也失败，默认发布版 4478055 条指令中 350 条命中，原单单元 348 条，多出的两条是 cvtss2sd。未增加整数算法中的浮点计算，不能声称整个主程序或驱动零浮点。默认和原单单元主程序的 83 次 MCP 响应逐字段一致。优化前后本机版仅有源相关 key、resources、bake_key 变化。九组运行的 10 个 MGB 和 19 张 PNG 哈希一致。

PGO 仅作用于主程序。训练使用不同分段、布尔操作、曲面、位移或尺寸、材质种子和单图任务，验证目录和数据分开，仍来自相似的开发夹具。llvm-profdata 合并 9039 个函数。相对 AVX2 + ThinLTO，PGO 改形 P50 从 33.26 ms 变为 30.24 ms，热渲染从 41.57 变为 42.04 ms。VPMULUDQ 从 108 条变为 19 条，VPSHUFB 从 412 变为 361，静态 CALL 从 212161 变为 199854。不能由此证明某个循环或内联决定退化。没有独立外部留出或第二台机器。

### 验证与复现

22 项定向单测和独立 hardware_paint_alpha_and_cache 集成用例通过。两图集在平移后均命中，修改材质后仅 sheet 复用。损坏的字节码副本被 shader_cache_integrity 拒绝且未写出图像。整数实体 72 项、6 个损坏探针、真实显卡 16 正交 + 30 透视 + 30 网格深度帧、11 相机拒绝、48 回放均得到预期结果。RGBA 脚本要求调试层，Release 运行被拒绝，启用调试层的本机版复验 16 项与 13 个负例通过。定向 rustfmt 与两个程序目标的严格 Clippy 已过，未执行本地全仓回归。远端 [Actions 失败记录](https://github.com/chappie220/mandrel/actions/runs/52975690641/job/164022244557) 对应的 visibility 顺序在开始快照中已正确，最终文件保持该顺序。未提交或触发远端 CI。

从仓库根目录在 PowerShell 7 运行，输出目录均需全新。perf-build.ps1 的主程序审计保留非零退出码。PGO 需要匹配的 llvm-tools 和仓库工作区测试生成的 target/alignment-t05-*/fixture.png。原始对照目录仅存在于本机，其他机器需取得对应未提交工作区，单独检出 HEAD 不含 0.5.1。

```powershell
cargo native
python -B acceptance/performance.py tmp/perf-baseline/mandrel.exe tmp/before-new --geometry --gpu --n 10 --frames 5
python -B acceptance/performance.py target/debug/mandrel.exe tmp/after-new --geometry --gpu --n 10 --frames 5 --compare tmp/before-new/report.json
python -B acceptance/performance.py target/release/mandrel.exe tmp/trace-new --geometry --gpu --trace
./acceptance/perf-build.ps1 -Candidate bmi2 -IntegerOnly
./acceptance/perf-build.ps1 -Candidate pgo
$bins = @("tmp/perf-integer.exe") + (Get-Item tmp/bench-*/mandrel-integer.exe | ForEach-Object FullName)
python -B acceptance/perf-integer.py tmp/rotation-new tmp/perf-solids/job-0.json @bins
cargo test --locked --features hardware-tests --bin mandrel -- perf_ dxil_contract instruction_audit integer_products_quotients_and_storage boolean_source_attributes_and_signed_volumes lattice_volume_and_bevel_error nested_rings_preserve_area_edges_and_order_independence constrained_refinement_retains_rims_and_area integer_cuts_survive_reindexing_and_far_translation hardware_integer_material_passes_and_reload exact_codes_and_odd_scanlines linear_resolve_coverage --test-threads=1
cargo test --locked --features hardware-tests --test materials hardware_paint_alpha_and_cache -- --test-threads=1
```

本机原始日志为 tmp/perf-finaltest.log、tmp/perf-materials.log、tmp/perf-pgo.log、tmp/perf-rgba-debug/result.json。实际发布二进制审计为 tmp/perf-actual-integer.json 和 tmp/perf-actual-main.json。tmp/perf-default-ir.json 与 tmp/perf-final-units.csv 对应全单元审计。构建和配对数据在 tmp/performance-results.json。指标仅适用于上述样本，未验证大场景峰值、窗口呈现、异步回读、跨适配器、逐帧骨骼更新或全部旧资产。

## 本次变更文件

- 构建和说明涉及 Cargo.toml、Cargo.lock、CHANGELOG.md、README.md、.github/workflows/ci.yml、.agents/skills/mandrel/SKILL.md、acceptance/performance.md、acceptance/performance.py、acceptance/perf-integer.py、acceptance/perf-build.ps1。
- 设备、存储、渲染与诊断涉及 src 下的 compute.rs、d3d.rs、shader_cache.rs、perf.rs、render.rs、visibility.rs、ibl.rs、resolve.rs、frame.rs、bake.rs、maps.rs、linear_maps.rs、precision.rs、exr.rs、trace.rs。
- 场景与工作流涉及 src 下的 main.rs、bin/mandrel-integer.rs、incremental.rs、mcp.rs、script.rs、scene.rs、studio.rs、studio/native.rs、query.rs、export.rs。
- 数学与几何涉及 src 下的 fixed.rs、mesh.rs、parametric.rs、planar.rs、solid.rs、contact.rs、csg/triangulation/flat_tree.rs、uv.rs、edit.rs、subdiv.rs、skinning.rs、hair.rs、sdf.rs。部分文件仅接入计时或为局部网格提供复制能力。
