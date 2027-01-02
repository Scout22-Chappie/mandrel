# 通用建模：外部客户端验收

[0.6.2 验收报告](results.md) · [各项实测和指纹](results.json)

`client.py` 只启动交付的 `mandrel.exe --version` 和 `mandrel.exe mcp`。它通过公开的 `load`、`export`、`exchange`、`studio` 工具操作文件，不链接引擎，不读取 Rust、仓库模型、私有贴图或历史结果。输入设计和测量分开：`cases.py` 生成原创工程、绘图指令和交换输入，`case_assets.py` 处理公开的 [MGB 格式](../mgb.md) 和活动图元。复用上级目录的 `exact_json.py`、`rational_math.py`、`mgb_oracle.py`、`integer_oracle.py`，只需 Python 标准库。可把这七个 Python 文件按原相对位置连同已交付程序复制到独立目录。

## 运行

使用 Windows x64、64 位 CPython 3.10 或以上。下列命令在仓库根目录运行，`--out` 必须是**不存在**的目录。无需网络、第三方 Python 包、原始照片或 DCC 软件。普通任务无 GPU 或烘焙依赖。

```powershell
# Windows CI：30 项，任一要求的自动检查未通过则非零退出
python -B acceptance/universal/client.py --exe target/release/mandrel.exe --out target/universal-ci --seed 6202

# 只跑指定编号，独立选取任务不改变对应输入
python -B acceptance/universal/client.py --exe target/release/mandrel.exe --out target/universal-local --seed 83197 --cases 1,2,5,23,24,26,27,28,29

# 单独保存物理 GPU 记录，不允许软件适配器回退
python -B acceptance/universal/client.py --exe target/release/mandrel.exe --out target/universal-gpu --seed 6202 --hardware
```

`--timeout` 为每个 MCP 进程设墙钟上限，默认 120 秒。每个编号独立使用 `seed × 100 + 编号`，选择名称、尺度、材质参数、旋转、分段、分支数或层级。重新运行请更换输出目录。相同输入跨版本是否仍产生同一文件，须以实际指纹和语义比较为准。本文说明方法，不预填通过数；未运行的项目为 `not_verified`。

## 覆盖范围

| 编号 | 输入和公开工作流 |
|---|---|
| 01–04 | 等边立方体；导入原创双三角形 OBJ 并折起一角、保留单面边界；低模拾取物；单材质极简长凳。 |
| 05–06 | 参数化办公桌改宽、四腿等边距联动；升降椅改变座高、靠背和伸缩柱随动。目标另用不含公式的实际尺寸构造。05 故意提交一次负宽度，要求拒绝、原文档不变，然后提交合法值。 |
| 07–10 | 在空白画布上锁定外轮廓和多个孔，Studio `blockout` 挤出支架；车削中空壳、端盖及散热片；套筒铰链和销轴；变截面弯管、内壁和法兰。画布只是输入坐标系。 |
| 11–15 | 双曲面产品；自由形变的偏口容器；含门洞的多房间布局；放射阶梯和栏杆；两条反向扭转的放样雕塑。 |
| 16–20 | 非规则细分石块；渐细的树枝与根；多足、翼形和非对称生物，均由控制笼、放样、扫掠等组合。 |
| 21–22 | 曲面折褶布和吊杆；独立弯曲、渐细的发束。验证静态形状，不是布料求解器、植发或动力学验收。 |
| 23–24 | 双关节机器人；局部 Morph 形变。对绑定、动作起点、半程和终点查询世界毫米坐标，核对编辑前后位移、半程线性及末端幅度。 |
| 25–28 | 多材质信标；100–144 个分层共享实例，仅改一个；真实 GLB 导入后局部编辑一个几何角及其 UV 分身；对带动画、蒙皮和 Morph 的 GLB 在形变边界选面并 `rebuild`，核对新增点插值、原属性和未编辑面。 |
| 29–30 | `atomic_batch` + `verify_after_write` 同源转出混合大小写 GLB、glTF、OBJ、PLY、STL，逐一重开；组合房间、旋梯和雕塑的多对象展厅。 |

原生任务先 `native_open` 和 `native_edit`，经 `native_save` 再导出 MGB，不烘焙贴图。另从目标设计直接导出，比较场景、材质、访问器和 BIN。23、24、26、27、28 使用 Mandrel 从零导出的网格，由客户端按公开 MGB 布局补充节点层级、共享关系或动画输入流；27、28 再经 `exchange` 生成实际 GLB。它们测试导入、编辑与传递，不把外部准备的绑定数据算作引擎自动绑骨能力。02 的原始四点面为客户端原创 OBJ。没有引擎内专用物体分支。

每项在建模进程 `session_save`，在另一个干净进程 `session_load` 并重新保存。检查活动场景、访问器布局和完整 BIN；原生工程还比较重放的 JSON 值。独立 `open` 最终 MGB、查询图元、无修改 `save`，要求 SHA-256 一致。读取实际文件而不是把导出成功当作通过。检查索引、极值、属性计数、三角形面积、按精确同位顶点焊接后的边界和非流形边；02 要求仍为非共面的开放面。立方体检查全体顶点距离谱，穿孔件检查欧拉特征，游戏道具检查面预算。装配验收不证明全局无穿插、工程配合或结构强度。

整数/有理数生成与检查沿用已有 oracle。工程三角函数经 256 位小数网格、60 位十进制工程输出；OBJ 坐标按 10⁻⁸ m 取整。动画漂移和中点误差小于 0.0001 mm；重建位置、UV 及 Morph 插值逐分量误差小于 10⁻¹⁰（位置单位 m），第二关节影响允许一个归一化 U16 量化单位。29 另比较按长度排序的所有三角形边长平方，差不超过 10⁻⁷ m²，仅适用于本任务的尺寸和刚性放置。格式固有损失见 `exchange` 原始回执，不把静态格式称为无损。

## 结果与判读

- `run.json` 固定程序、客户端及 oracle 的 SHA-256、版本、平台、种子和运行选项。`summary.json` 按任务及检查阶段分别计数。每个编号目录内 `report.json` 给出任务要求、输入条件与指纹、操作及次数、每次请求耗时、失败、恢复、资源、模型与各项结论；`design.jsonl`、`reopen.jsonl` 保留实际请求和响应，`.stderr` 和 `*-failure.txt` 保留错误证据。`session.json`、源文件和依赖要保存在一起。
- `attempt_count` 计发出的 MCP 工具调用，`operation_counts` 计请求里的操作，失败批次不代表其中的每步均执行。`failure_count` 包含 05 预期的拒绝，`recoveries` 仅在确认回滚且修正后成功保存时增加；其他失败不盲重试。墙钟纳秒包括启动、I/O 和独立审计；`cpu_ns` 与 `peak_working_set_bytes` 是 Windows 对两个 Mandrel 进程退出前分别读取的内核加用户时间与峰值工作集，不含 Python。`artifact_bytes` 为写报告前文件占用字节，不是内存。没有逐进程显存计量，`vram` 标为 `not_verified`。
- `pass` 仅表示本次要求的自动检查通过；几何成立但其他必要阶段未通过为 `partial`，错误或断言不满足为 `failed`，明确不支持为 `unsupported`，缺依赖环境为 `blocked_by_environment`，没执行或无证据为 `not_verified`。检查 `geometry`、`reload`、`replay`、`fidelity`、`render`、`visual` 各自的状态，不能以总状态覆盖它们。
- `--hardware` 额外要求 D3D11 物理适配器。每项生成三张不同视角的灰模、遮罩、深度和部件 ID 拼图，检查 `adapter.actual`、非零覆盖率、PNG 完整性和像素覆盖数。未请求时 `render` 未验证。即使出图通过，`visual` 仍为 `not_verified`；这不是 PBR 质量或审美结论。独立评审者应另存署名、模型与图片指纹、任务要求、相机、可见问题、遗漏视角和逐项判定，不改自动证据。

## 独立留出协议

1. 由不参与开发的评测方在揭示输入前冻结 EXE、客户端、公开帮助/Schema、系统环境、容差、操作和时间预算及通过规则，签存哈希。固定版本后抽取新随机种子是泛化压力测试，**不算**独立资产留出。
2. 冻结后由评测方提供开发期间未出现、有权使用的原创工程或资产。输入及其依赖、任务书和保护清单分别散列；预先登记允许变化的区域、动画时刻、格式损失、目标尺寸和留出相机。开发者看不到评分真值。既有样例、这 30 项或其改名版本不得充当留出集。
3. 在无源码、无历史结果的隔离工作目录用冻结程序执行。评测方仅可用 `mandrel skills`、`mandrel studio --help`、MCP 公开发现工具与实际 CLI/Studio 命令。对新资产先 `open`、`query_asset_capabilities`、`query`（原生工程用 `native_open`、`native_query`），依任务实施局部编辑，分批 `session_save`、`save`；在另一进程 `session_load` 后重放交付，再开最终文件查询、测量。新资产由独立评测方驱动，不套用本客户端已知的图元或容差。记录全部调用、分支、失败、资源、散列和真实 GPU 读回。禁止修改程序、替换资产或删掉失败项。
4. 评测方离线对照保护清单、实际文件和独立测量。盲评者仅看任务书和随机排序的多角度输出，几何与视觉分开出具结论。公布分母和六类状态、未覆盖条件及证据清单；不公开受限原件。任何揭示后修补都需新版本、新冻结和未用过的留出集。未交付独立结果之前，`independent_holdout` 始终是 `not_verified`。
