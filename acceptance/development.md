# Mandrel 定向开发记录

本页保留第一轮 0.3.1 构建的历史开发证据。后续结果见 [补充开发记录](continuation.md) 和 [整数验收](integer.md)。

## 冻结条件

基线 5f8255c75b8f22bb908f638d93123a2771e387a9，master 工作区初始干净。原有 tests、acceptance、AGENTS、源码和任务书 SHA256 在 tmp/baseline/freeze.csv。以该提交的 requirements、capabilities、tests、single-view 和原断言为准，保持 200 项操作（172 partial）和 35 个案例（15 partial）为分母。旧报告无授权效力。开发证据和公开回归不进入留出集。正式独立评价 pending。真实照片泛化待验证。

Windows x86_64 MSVC，rustc/cargo 1.101.0，release，GTX 1050 Ti 驱动 32.0.15.8278，WARP 分开统计。paired.py 冻结回放使用 single_view_t05 的 320×240 程序图、原相机与 0.5 原图像素双向连续上限。原协议 RMS 0.2 只诊断，显式优化才允许继续，已通过的硬约束不得回退。额外比较原生编辑、非法负尺寸、保存与回滚、撤销、256² seed 137 烘焙和 GLB 导出。热预览预热 3 次、测量 20 次。记录完整 JSON-RPC、单份结构对象字节、进程峰值工作集与文件摘要。无实际模型、分词器、客户端可见序列或 GPU 计时器，不能据此换算词元、显存或模型重试率。

## 问题与复核方法

- RMS 是双向顶点统计，只有每个必检对象的连续界与全局约束通过后才优化 RMS。每轮在有限步长和存储精度下重测，达到预算或无改进保留合法解。无解与不可观测分开记录。保留原 0.375 对线和 0.75 对图反例。
- 直通 RGBA 输入，线性光照积分按覆盖加权，过滤时预乘。透明 RGB 无观测意义。按像素线性时间空间，零覆盖不能推断颜色。8/16 位、改名和隐藏色变换保持可见结果，文件身份可变。
- 分块复用全局投影和近远面，逐像素验证深度、ID 和重叠。总量上限每通道 67108864 像素，单块含边不超过 4096，坐标遵守 D3D11 上限。强制小块与整图比较，另测 4095、4096、4097、6000×2000。无图时仅保留块与接缝，显式拼图另计。
- 结果展示与操作分离。按会话和修订隔离详情，过期、跨修订和重复写入不允许当作新成功。精简与完整路径共用计算和文件，比较失败定位、几何和实际重载。
- 连续界的索引只剪去不可能改善两个端点及共同上界的候选，等距按原序号决定。退化和预算语义保持原样。以全扫描逐字段核对。
- 正式状态按正确完成、正确拒绝、误通过、误拒绝、未决、资源超限、不支持、未执行区分。未测量的组合不排除也不计为通过。
## 开发覆盖与复算边界

- P0.1、P0.2。对照 GitHub CI #5 的 Windows job 163701838259 与 tmp/baseline/hybrid.log。原失败行 tests/hybrid.rs:273，测试未改。相同场景的更新、撤销和 inspect 共用检查报告构造。手动检查 Cargo 入口、帮助、握手、窗口代码与 GLB。Git 跟踪路径与内容检索 agent-model 的分隔符变体及 mandrill、mandrell 未发现旧产品入口。小写命令、包、技能目录、MCP ID、临时目录和大写 MANDREL_STUDIO_ADAPTER 是机器标识。保真编辑保留输入 generator。未改历史归属。
- P0 C1–C5。定向用例包括 RMS 未达标时继续、零预算、非法目标、16 位隐藏颜色、整图与小块、超预算无图输出、96 次编辑加撤销重做重载、报告错配、内嵌 PNG 及材质替换、透明层拒绝认证和普通保存。variants.py 对 2 像素宽孔、镜像、等价分段、不同物理比例与主点及多区域和原生标量修订复测。故障定位保留在 tmp/workflow-c.log、tmp/workflow-d.log、tmp/paired/variants 和 tmp/paired/challenge2/faults.json。未缩小原阈值适用对象。
- P0.4。可按会话压缩结果、按指针取证据、序号防重放、限制步骤、解析前步引用、校验恢复起点与逐步指纹。完整结果仍主要在内存构造后摘要。没有跨重启去重、通用增量变更流、全部字段按需生成或图像局部裁剪协议。序号不覆盖未协商的旧请求。
- P1。八个分组入口均有 Rust 执行路径。只在指定动作内试修，不能为全部九类缺陷自动生成动作或证明修复唯一性。拟合复用原约束和缩步，没有全自由度联合优化。参考分割限于像素网格遮罩、透明度和边界色假设。消失点、多视角相机估计、自动结构线分类、跨形状排序、复杂反光分离、遮挡感知材质置信图、自动问题视图排序未完成。未交付新的分品类质量配置或五维独立还原评分。显式诊断图和烘焙目录有各自的文件生命周期。
- 性能。索引在目标段中位数拆分，构建 O(n log n)，最坏查询 O(n)，额外空间 O(n)。距离近似不会代替原区间证明。D3D11 灰模复用同线程的设备和固定 shader 状态。PNG 压缩只复用与当前完整回读、尺寸完全相同的结果。顶点、目标和 staging 尚未完整池化。未实现通用场景脏集、遮挡层次索引及通道级烘焙失效。未测 VRAM、完整 GPU 时间线、全生产任务收益或普遍的额外延迟。
- P2。原有 200 项中 28 tested、172 partial，35 案例中 20 tested、15 partial。按当前清单复算，没有把历史覆盖升级为本次验收。本轮没有全矩阵重跑。未覆盖全部绑定映射、蒙皮与动画时刻认证、多层透明证明及八类各三结构两条件外部留出。对于独立留出计划的最少 48 个条件，正确完成、正确拒绝、误通过、误拒绝、数值未决、资源超限、已判定不支持均为 0，未执行 48。没有独立成功率。
- 独立计算与外部独立验收分离。prism_oracle.py 只读冻结输入和 GLB，从索引、坐标、闭合有向边重建正交端盖，按目标条带与端圆覆盖区间二分，精度 1e-8 px，临界值未决。仅限无变换、分离投影、每个部件各角色唯一的直边环。未证明曲面、厚度、材质、ID、图片真值或任意遮挡。挑战脚本使用真实文件与新进程，部分篡改由同程序重载识别。所有这些数据均属开发集或公开回归，外部独立验收 pending。

## 复现

在同一仓库根目录运行。基线二进制在原始 HEAD 构建后单独保留于 tmp/baseline/mandrel.exe。基准任务不可混用已经运行的输出目录。先执行定向测试 single_view_t05 取得其生成的 fixture.png。以下使用本轮冻结副本的输入。两种设备分别串行运行，目录须是新路径。

```powershell
$env:CARGO_PROFILE_RELEASE_INCREMENTAL='true'
cargo check --locked --bin mandrel
cargo build --release --locked --bin mandrel
cargo test --release --locked --test hybrid stdio_transaction_and_replay -- --exact --test-threads=1
cargo test --release --locked --test agent_workflow -- --test-threads=1
cargo test --release --locked --bin mandrel -- studio::subpixel:: sample::coverage_tests:: --test-threads=1
cargo test --release --locked --test workspace -- tiled_review original_image_is_a_distinct_verdict weak_trace_and_repair simultaneous_assembly parameter_only_native_verification strict_mcp_and_recheck replay_best_after_budget independent_alignment_and_skills optional_quality_and_unrestricted_export real_frame_exchange_and_foreground_shell --exact --test-threads=1
cargo test --release --locked --test artifact_verification -- single_view_tamper single_view_budget_and_invalidation single_view_atomic --exact --test-threads=1
cargo test --release --locked --test alignment -- single_view_t05 single_view_concave_hole single_view_trace_pixels single_view_seeded_assembly --exact --test-threads=1
cargo test --release --locked --test materials -- linear_sample_paint_alpha_and_cache_warp marked_views_contours_holdout_and_projection --exact --test-threads=1
$exe='target/release/mandrel.exe'
$image='tmp/baseline/warp/fixture.png'
foreach ($adapter in 'warp','hardware') {
    python -B acceptance/paired.py tmp/baseline/mandrel.exe $image "tmp/repeat/$adapter-old" --adapter $adapter
    python -B acceptance/paired.py $exe $image "tmp/repeat/$adapter-full" --adapter $adapter
    python -B acceptance/paired.py $exe $image "tmp/repeat/$adapter-compact" --adapter $adapter --compact
    python -B acceptance/compare_pair.py "tmp/repeat/$adapter-old" "tmp/repeat/$adapter-full" "tmp/repeat/$adapter-compact"
}
python -B acceptance/variants.py $exe $image tmp/repeat/variants
python -B acceptance/challenge.py $exe tmp/repeat/warp-full tmp/repeat/challenge
python -B acceptance/stages.py $exe $image tmp/repeat/stages
```

## 配对结果

冻结二进制 SHA256 为 9f12a7ed29595d08e8f7bf690c3b43db85ccbf3c780619e297660b7ce7173975，路径 tmp/delivery/mandrel.exe。原版 SHA256 为 52bf59c87cc6b695262edf9a28e245862aa2bf357bed4a8881d0e75a76c56e17。冻结清单见 tmp/delivery/freeze.csv。冻结后的测试发现目录追加了本次新增的 BVH 对照测试名，未删除或改变任何旧断言。反馈协议边界探针在冻结后单独运行。原版 trace 位于 tmp/baseline/{warp,hardware}。新 trace 位于 tmp/delivery/{warp,hardware}-{full,compact}。各目录 metrics.json、trace.jsonl、verification.json、实际工程与 GLB 互相对应。

| 同设备固定轨迹 | 版本与模式 | 请求 / 响应字节 | 单份结构对象字节 | 热预览 P50 / P95 ms | 主进程峰值工作集 B | RPC 耗时之和 s |
|---|---|---:|---:|---:|---:|---:|
| WARP | 0.3.0 原版 | 8412 / 368076 | 175640 | 37.18 / 38.23 | 408764416 | 18.02 |
| WARP | 0.3.1 full | 8412 / 393334 | 187589 | 10.70 / 10.89 | 408711168 | 13.48 |
| WARP | 0.3.1 compact | 8529 / 34517 | 30232 | 10.34 / 10.96 | 408096768 | 14.02 |
| GTX 1050 Ti | 0.3.0 原版 | 8520 / 368752 | 175978 | 222.03 / 228.28 | 428789760 | 23.96 |
| GTX 1050 Ti | 0.3.1 full | 8520 / 394070 | 187957 | 11.89 / 12.69 | 428929024 | 13.72 |
| GTX 1050 Ti | 0.3.1 compact | 8637 / 34599 | 30314 | 11.62 / 11.99 | 428818432 | 13.57 |

原版和 full 都为 33 次，compact 多 1 次 configure，包含 1 次预期拒绝的非法编辑。compact 请求多 117 字节，响应少 90.62%，单份结构体少 82.79% / 82.77%。full 因增加证据字段响应增加约 6.9%。WARP 成功编辑单份 JSON 为 147 B，失败 283 B。compact 的 same_report 直接比较会因详情引用和 changed 不同为 false，故另用 full 全字段、实际保存数据及 details 重载复核。整体轨迹各运行 1 次，只有同会话 23 次预览中的后 20 次用于预览分位数。主进程工作集不计子进程和 VRAM。没有实测模型轮次和词元收益。

同设备逐个比较全部 PNG 与规范化 GLB（只移除 generator，BIN 逐字节），错误码、连续上下界、迭代后和重载上界相同。每条轨迹的终态几何最大上界为 0.000004365811437428765 原图像素。开发复算上界 0.00000436604122979736328125。图像边缘没有独立真值。原反例保留对线 0.375、对图 0.75 的差别。

分段测量位于 tmp/paired/stages 与 tmp/delivery/stages。WARP compare、带 overlay 的 compare、候选复核、review_overlay 的 P50 分别从 0.44、2.70、21.57、20.62 ms 变为 0.46、1.19、21.54、10.63 ms。两次均为开发中间对照，不代表所有场景。窄孔小块曾出现一个灰模像素 1 码差，改为在像素着色器按全局投影计算透视正确权重。保持原重叠深度容差及整幅通道指纹相等断言。错轴候选曾在几何计算中以 invalid_studio 被拒绝，早于提交文件与报告错配的诊断。成对重载现先拒绝模型或合同字节身份不符的报告，匹配后仍完整重算。

- tmp/delivery/challenge/faults.json 记录 24 项故障及对照。包含合法异物帧、删记录、单向距离、漏件、旧版、改写 RMS 或结论、单位、坐标、写前数据、尖峰、孔、常量判定和仅认识公开样本的隔离变体。另用现有真实帧交换、遮挡和旧缓存回归。不能推断全部验收故障都已排除。
- tmp/delivery/variants/variants.json 记录 5 组变形，原生参数从 0.04 m 拟合到 0.04037499454626732 m，解析目标 0.040375 m。正交棱柱实测覆盖与扣除窄孔的面积相符。
- tmp/delivery/protocol/checks.json 记录 12 项协议边界。复现用 `python -B acceptance/feedback_probe.py tmp/delivery/mandrel.exe tmp/repeat/protocol`。包含重复键、缺参、错误模式、分页、过期修订、跨会话、淘汰、65 步末步失败与回滚、CLI 步骤选择。
- tmp/delivery/preview.json 记录 WARP 单帧窗口模式与实际窗口标题。初始标题 Mandrel，动态标题 Mandrel [normal] 后附快捷键。MCP initialize 与命令行版本均为 0.3.1。

## 最终定向测试

0.3.1 Release 在 tmp/delivery/ 下的日志合计 44 项通过，0 项失败或忽略。agent.log 11 项，workspace.log 10 项，special.log 4 项，artifact.log 3 项，negative.log 1 项，alignment.log 4 项，hybrid.log 1 项，subpixel.log 8 项，materials.log 2 项。补充命令如下。

```powershell
cargo test --release --locked --test artifact_verification single_view_wrong_decisions -- --exact --test-threads=1
cargo test --release --locked --test workspace -- permutation_and_orientation clearance_backtracking_global_recheck analytic_arc_refinement_and_reload subpixel_hole_and_clipping --exact --test-threads=1
cargo clippy --locked --bin mandrel --test agent_workflow -- -D warnings
```

cargo check、Release 构建、上述定向 Clippy、改动文件 rustfmt 检查和 git diff --check 通过。初次按错误模块名筛选的 0 项结果未计入统计。现有 CI 的 unit 筛选实际发现 7 项，和追加后的验收目录一致。工作区原有测试文件对照冻结清单未变动。未执行全仓工作流，未触发远端 CI。未发布、提交或打标签。
