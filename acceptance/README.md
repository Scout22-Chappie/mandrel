# 单图与资产检测记录

## 0.7.5 跨节点联合编辑

[镜像、父子变换、自适应角点、重载与 0.01 mm 弦高验证](fillet/precision/results.md)。

## 0.7.4 跨材质角点与装配

[联合窗口、三材质球角、双材质曲面补片、4096 实例及显卡对照](fillet/assembly/results.md)。

## 0.7.3 特殊圆角及大网格

[连通百万面、双侧缺轨、曲面 G2、跨图元材质缝及显卡回读](fillet/extended/results.md)。

## 0.7.2 已有网格圆角

[解析误差、属性与拓扑、局部耗时、物理 GPU 对比图及复现命令](fillet/results.md)。使用原生程序化样件，不依赖外部模型。

## 0.7.1 Windows CI 设备迁移

[工作流](../.github/workflows/ci.yml) 不再执行 WARP 或自动选卡。普通 Windows Runner 上禁止 Direct3D 创建设备。`python -B acceptance/ci_device.py` 预检工作流、调用脚本和共用单图任务；主程序、独立整数程序及其子进程在 D3D11 和 D3D12 创建设备前另行执行设备策略，拒绝软件和隐式回退。

| 类别 | 迁移和保留范围 |
|---|---|
| 普通 Windows | 主程序和独立整数单测、几何与拓扑、整数 IR 和二进制审计、实体、CLI/MCP 回放、相机输入拒绝（9 项）、纯 CPU 单图与混合集成用例、通用工作流和不带 `--hardware` 的公开客户端。资产交换和游戏交付与 StrataWeave 公共兼容性分别运行，不需要私有引擎。 |
| 无设备着色器编译 | 两个二进制都运行编译组顺序、整数反汇编、错误源码拒绝；原先同一测试内的 `CreateComputeShader` 拆到物理设备组。 |
| 物理 Windows GPU | `hardware-tests` 的光学、织物、IBL、可见性、UV、材质与编译组、反向线和纹理；整数正交、透视、网格、Studio 画布及两项回读深度越界；材质、金属、相机、雕刻、运动、CLI、Studio、MCP、单图验收和回放；公开客户端的像素覆盖。 |
| 仍不运行 | 原先依赖本地模型的灯、发束、人像、服装、镜头、卡钳、夹爪、避震等用例仍排除；其中软件与双设备比较、自动选卡分支保留历史源码，不算作硬件通过。 |

混合测试按 [hardware.json](hardware.json) 的精确测试名分流；其余自包含测试归 CPU。[check.ps1](check.ps1) 对照发现清单、[tests.json](tests.json) 与实际通过名，拒绝缺失或被忽略的必测项。分组复现使用 `./acceptance/check.ps1 -Release -Device cpu -IncludeIntegration` 或 `-Device hardware`，后者完成后再执行 `./acceptance/replay.ps1 -Adapter hardware`。

只有默认分支推送且配置 `MANDREL_WINDOWS_GPU_RUNNER` 才运行受保护的 GPU 作业，不恢复 PR 缓存或构建产物。PR、非默认分支和未配置 Runner 时作业为 `skipped`；没有实际设备记录的结果为 `not_verified`，不得据此宣布通过。硬件初始化或读回失败直接报错。CI 核对实际 DXGI 软件标志、请求与实际类型及名称，`hardware-review` 保留 `ci-adapters.jsonl`（名称、厂商 ID、设备 ID、功能级别）、回放和覆盖证据。

0.7.0 见[资产生产与交付验收](game/results.md)、[兼容矩阵](../docs/ASSET_COMPATIBILITY.md)和[配对性能](../docs/PERFORMANCE.md)。

0.6.2 见[通用验收](universal/README.md)、[配对性能](universal/performance.md)与[能力和证据矩阵](../docs/UNIVERSAL.md)。本页以下为 0.3.0 历史记录，基线为 `25be3634a068300bd9309eaf0afe34548851a97d`。原始附件的验收阈值只用于主动请求的检测和配对报告。普通导出不要求检测，未检测与不合格均可另行保存或导出。

- [技能指令](../.agents/skills/mandrel/SKILL.md) 供模型执行。CLI 使用 `mandrel skills`，MCP 调用 `skills`，两者共享编译进二进制的 Markdown。
- [requirements.json](requirements.json) 保存附件摘要、E01–E15、T01–T35 的原始条件和解析四边形的预期值。后续用户指令见 [capabilities.json](capabilities.json) 的 overrides。
- [capabilities.json](capabilities.json) 的 stages 对应阶段、实现符号和测试名，operations 记录 200 行载体与子操作，cases 按 T 编号记录实测覆盖和差距。通过编号关联原始要求，通过测试名称定位断言。partial 表示只覆盖了部分组合。没有测量过的参数范围、负例、撤销重做或跨载体组合均不推定通过。
- [tests.json](tests.json) 指定这次执行的测试。另有原有资产无关的定向回归，见 also_run。PowerShell 脚本 `check.ps1` 对照测试发现清单、实际测试名和通过数，并将逐组运行记录写到 target。Windows CI 使用 `-Release`，另行执行 [replay.ps1](replay.ps1)。
- [single-view.json](single-view.json) 展示主动验收一件资产的完整流程。[Studio 说明](../docs/STUDIO.md#单图红线与灰模) 另有无需检测的路径。

## 命令和证据

```powershell
mandrel inspect scene.json
mandrel export scene.json -o scene.glb
mandrel export scene.json --without-maps -o plain.obj
mandrel check scene.json --geometry-only
mandrel check scene.json --adapter hardware
mandrel check scene.json
mandrel check-alignment expected.json scene.glb
```

`check` 检查几何、材质定义和已烘焙的贴图。设备选项会绕过缓存并从真实 D3D11 回读检查，不覆盖贴图目录。独立检测保留原阈值和错误码。普通操作保留格式、拓扑、显式约束、图集一致性和实际设备错误。贴图缺失时根据返回的 textures 字段区别未配置、未烘焙和明确排除。导出的文件不会继承历史验收状态。

1. 冻结原始图像指纹、相机、全场景节点、允许的编辑集合、强制曲线和厚度。每次比较均枚举全部可达图元。清单与产物的内部指纹是内容配对标识，没有签名授权功能。复核必须使用最初冻结的清单。
2. 从投影三角形提取有向环，计算轮廓和结构线对其他三角形的深度遮挡区间。透视使用倒深度。无法证明的遮挡和重叠不予认证。普通棱柱检查前后盖、墙面、厚度、面积和体积。登记的静态实体另查固定拓扑、位移预算、体积、深度和保序对应。
3. 每一方向逐段求连续距离界。对每个源区间，用该区间两端到同一目标线段的距离上界取最大值，利用凸性覆盖整段。再在全部目标段中取最小值。跨阈区间继续二分。保留叶区间、上下界、最近段、最差点和修正向量。距离、投影及分段插值使用向外舍入，冻结的变换矩阵和相机基向量按实际输入处理。曲线离散另计弦差预算。未决无法生成合格报告。
4. 在真实 D3D11 设备上检查送绘数据、覆盖、ID 与深度可视化。CPU 以 1/256 纹素网格和左上规则核对像素中心。深度使用 8 位可视化，容许相邻一个码值的差，未逐位比较 D32_FLOAT。分块用重叠边缘核对。像素一致性和 IoU 只用于交叉检查。
5. 主动请求 `save_verified` 时才隔离写出候选，另起进程重读实际文件、重算指标和重新送绘。模型与报告不覆盖已有文件，使用同卷硬链接，配对报告最后提交。诊断 PNG 和中断留下的隔离目录均不算验收结果。`check-alignment` 的结果只描述本次重算。
6. [oracle.ps1](oracle.ps1) 针对解析正交四边形直接读 GLB 字节，复算已知端点。[audit.ps1](audit.ps1) 只读检查全部发布场景的必检条目、叶区间覆盖、最差点距离及两端模型 SHA-256。脚本对浮点复算差异的校验不改变原始精度上限。程序内的重载验证和写前测量共享部分代码。

## 分阶段状态

| 阶段 | 已实施和定向验证 | 边界及尚未验证的部分 |
|---|---|---|
| 0 | CLI、MCP、重复键拒绝、批次回滚、清单对账、独立质量和单图检测 | 受保护 CI 未运行 |
| 1 | 正交与透视、旋转相机、已知角点、深度与平面反投影、裁切和径向预览换算 | 真实镜头畸变需先校正，带 EXIF 的图像需先规范化 |
| 2 | 锚点、圆弧、样条、椭圆、吸附、手柄连续性、弱边及遮挡样本、SVG 和 JSON | 追踪依赖粗线，未验证任意自然图像的边缘真值 |
| 3 | 凹环与孔、旋转体、放样、扫掠、控制笼、细分和多件装配 | 验收绑定以边链和投影环为主，任意重心点、参数和跨图元段的持久联动未完整覆盖 |
| 4 | 动态遮挡区间、双向界、整图及分块读回、最差处放大 | 一般多层自遮挡、透明与变形场景没有通用认证证明 |
| 5 | 固定深度或平面、平面刚体、软权重、间隙与装配、参数和局部顶点 | 硬约束阻止非法试步，未实现任意约束联合求解与自动选择所有自由度 |
| 6 | 拆边、拓扑操作、曲面笔刷、九类修复、共享实例、UV 缝与姿态、分支和回放 | 局部操作受索引布局和属性缝约束。跨缝蒙皮和圆弧增密分别测试，未做同一动画资产的联合认证 |
| 7 | 预算恢复、缩步、真实中断、跨修订帧、薄壳、配对与文件重载 | 仅认证受支持的静态自包含资产。未验证断电、全系统并发竞争与外部留出样例 |

本地总体为 `implementation_status=partial`，`independent_review=pending`。独立方仍需在实现目录以外控制清单、验证器和新种子。测试文件均为本地生成，未上传外部服务。

## Windows MSVC 复现

```powershell
cargo check --locked --bin mandrel
cargo clippy --locked --bin mandrel --test alignment --test workspace --test artifact_verification --test edit_contract --test quality_gate --test hybrid --test materials --test warden --test outfit --test groom --test registration -- -D warnings
cargo test --locked --test studio -- --test-threads=1 fit_review_and_holdout rebuild_pose_review_and_collision mcp_topology_and_rollback reject_conflicts_and_unsafe_references preserve_shared_skinned_scene routed_socket_follows_parent remove_interior_preserves_survivors rebuild_transaction_and_lock_guards folding_morph_self_collision
cargo test --locked --test quality_gate reject_puppet_and_eighty_thousand_triangle_sphere -- --exact
cargo test --locked --test materials -- invalid_graphs_and_formal_evidence saved_distributions_separate_paint_and_metal --test-threads=1
cargo test --locked --test hybrid -- cages_forks_and_fields half_edges_and_brush_validation --test-threads=1
cargo test --locked --bin mandrel quality_gate::character_tests::reject_raw_character_cages_before_deserialization -- --exact
cargo build --locked --release --bin mandrel
./acceptance/check.ps1
./acceptance/replay.ps1 -Adapter hardware
./acceptance/audit.ps1 -Directory $hardwareDirectory
```

将硬件回放输出的目录路径赋给 `$hardwareDirectory`。每个场景保留原图、初始模型、可编辑标注、诊断图、逐轮 JSON、候选和复核结果。MCP 另有 JSONL 对话。失败时从对应 stderr、输入任务与隔离目录重放。以下是历史结果，不代表当前 CI 已执行。

## 2026-12-31 本地结果

74 项定向清单测试和 15 项关联回归通过。清单内零跳过、零过滤、零超时、零缺项。纯数学筛选排除了 100 项清单之外的单元测试。已单独检查改动文件格式和相关目标的 Clippy。未在本地跑全仓测试或遍历历史模型。

发布版设备为 Microsoft Basic Render Driver 与 NVIDIA GeForce GTX 1050 Ti。28 组对应模型的 SHA-256 和重载误差上界逐项相同。表中单位为原图 px，误差按原始数值计算。结果限定于相应冻结任务。

| 场景 | 初始上界 | 最终上界 | 重载上界 | 最差曲线 | 接受轮数 | 对线 |
|---|---:|---:|---:|---|---:|---|
| t05 | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| perspective | 4.557588079924588 | 0.000007219457756336021 | 0.000007219457756336021 | body.outer | 5 | verified |
| hole | 4.472138220761251 | 0.00000322361411595659 | 0.00000322361411595659 | body.outer | 1 | verified |
| local | 4.000002205372165 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| trace | 4.472137067948049 | 0.000003002142497412271 | 0.000003002142497412271 | body.outer | 1 | verified |
| manual | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| resume | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| mcp | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| parent | 5.9999988079073345 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| arc | 0.7600017881394238 | 0.3457608258106693 | 0.3457608258106693 | body.outer | 1 | verified |
| param | 10.000000894069743 | 0.000017886980535417083 | 0.000017886980535417083 | body.outer | 1 | verified |
| joint | 4.472137487720124 | 0.000005092623203410183 | 0.000005092623203410183 | rim | 1 | verified |
| truth | 0.3750001788163838 | 0.3750001788163838 | 0.3750001788163838 | body.outer | 0 | verified |
| ordered | 0.000004365811437428765 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 0 | verified |
| mode0 | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| mode1 | 4.472137461064489 | 0.27951004324894585 | 0.27951004324894585 | body.outer | 4 | verified |
| mode2 | 4.472137461064489 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 1 | verified |
| permutation | 0.000004365811437428765 | 0.000004365811437428765 | 0.000004365811437428765 | body.outer | 0 | verified |
| seams | 0.000005092623209098336 | 0.000005092623209098336 | 0.000005092623209098336 | right.edge | 0 | verified |
| needle | 0.0000016885718946277163 | 0.0000016885718946277163 | 0.0000016885718946277163 | slit | 0 | verified |
| anchor-step | 3.2500062584889307 | 0.2530176639706155 | 0.2530176639706155 | body.outer | 3 | verified |
| backtrack | 4.000002145767695 | 0.4999994859132168 | 0.4999994859132168 | tab.edge | 3 | verified |
| varied-12071 | 3.605556796939329 | 0.000005757944556376172 | 0.000005757944556376172 | body.outer | 1 | verified |
| varied-41011 | 4.031133694418714 | 0.000007353387250829323 | 0.000007353387250829323 | body.outer | 1 | verified |
| varied-65521 | 4.47212777160551 | 0.0000022405323023143784 | 0.0000022405323023143784 | body.outer | 1 | verified |
| assembly-9173 | 6.743843755175606 | 0.0000040815040237771965 | 0.0000040815040237771965 | tab.edge | 1 | verified |
| assembly-11699 | 6.6114904686527876 | 0.0000043998565366590915 | 0.0000043998565366590915 | tab.edge | 1 | verified |
| assembly-44267 | 4.25819106778688 | 0.000004365404548829878 | 0.000004365404548829878 | tab.edge | 1 | verified |

每台设备检查了 351 个双向证明叶区间。带孔任务 320 × 240、40 面、2 条曲线、1 个接受候选。1× 与 4× 采样分别覆盖 76,800 与 1,228,800 个采样点。按 WARP 和硬件顺序，主任务耗时分别为 657 和 2735 ms，父进程工作集峰值采样分别为 57180160 和 76595200 字节。包含进程与文件开销，不含子进程内存和显存。

trace 的红线对独立解析边缘偏差上界为 0.0075910374907749035 px，模型对该边缘为 0.007592888928444316 px。truth 的模型对线通过，但相对解析边缘约为 0.75 px，model_to_image 为 fail。其余没有独立图像真值的任务只认定为 approved_reference，不据此推断真实图像精度。
