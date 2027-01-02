# Mandrel

**0.1.0 · 跨节点联合编辑与自适应角点** — 运行 `mandrel studio acceptance/fillet/precision/cross.json`，在三节点上重建弦高不超过 0.01 mm 的 R5 球角。参见[圆角指南](docs/FILLET_REPAIR.md)、[重载测量与物理 GPU 对照](acceptance/fillet/precision/results.md)。

从[文档总索引](docs/README.md)、[能力矩阵](docs/ASSET_COMPATIBILITY.md)、[操作发现](docs/OPERATIONS.md)和[自主编辑示例](docs/AGENT_WORKFLOW.md)开始。`mandrel capabilities` 无需载入场景。用 `mandrel check scene.json --profile basic` 只执行基础路径；不传 Profile 时保留旧版严格检查。参见[规则](docs/QUALITY_PROFILES.md)、[操作栈](docs/NONDESTRUCTIVE.md)、[约束求解](docs/CONSTRAINTS.md)及[属性保真](docs/ASSET_EDITING.md)。

[游戏资产](docs/GAME_ASSETS.md)介绍受约束 LOD、碰撞体、实例和平台预算。[StrataWeave 正式 v1](docs/STRATAWEAVE.md) 交付单个多场景 GLB、Prefab Sidecar 和独立生产报告。参见[跨仓验证](acceptance/interop/README.md)、[性能测量](docs/PERFORMANCE.md)和[五类资产验收](acceptance/game/results.md)。[公开 CI](acceptance/README.md) 不依赖私有引擎；图形测试仅在受保护的物理 GPU Runner 执行。

[通用资产交换与格式矩阵](docs/EXCHANGE.md) 介绍 GLB、glTF、OBJ、STL、PLY、纹理编解码、PBR 预设和批处理。已有文件可用 `mandrel convert scene.glb -o edit.mgb` 或 Studio 打开。

日常修改主程序使用 `cargo build --release --locked --bin mandrel`。发布两个程序使用 `cargo build --release --locked`。Mandrel 包启用增量编译和 256 个代码生成单元，保留通用 x64 指令集。原单单元构建使用 `cargo build --profile reference --locked`。详见[增量构建验证](acceptance/incremental.md)和[性能实测](acceptance/performance.md)。

在本机开发时可用 `cargo native` 构建主程序。该命令沿用 test 的一级优化，只对 Mandrel 启用当前 CPU 的指令集并保留行号调试信息。产物位于 `target/debug/mandrel.exe`，请勿分发给指令集不同的机器。默认发布版不绑定本机 CPU。

[线性贴图和 HDR 成片](acceptance/rgba.md) 支持可选的 RGBA32F、HALF、PNG16、PNG8 和自动图集精度。原有工程仍按 bake.bit_depth 工作。

需要整数计算时，使用 [整数建模与验收](docs/INTEGER.md) 中的 `mandrel-integer.exe`。该入口支持[定点实体构造](docs/INTEGER.md#定点实体)、整纳米网格、有理仿射编辑、正交轮廓复核、整数透视相机、D3D11 多样本出图和覆盖区纹理复算。主程序用 [MGB 容器](acceptance/mgb.md) 读写整数场景。布尔内核使用宽整数，Studio 离屏预览使用整数计算着色器。主 PBR 和烘焙着色器使用整数算术。主程序的链接依赖、历史资产与外部驱动另行审计，不能据此认定整个项目已无浮点。详见[迁移与验收记录](acceptance/fixed.md)。

新客户端可用 MCP `configure` 开启精简结果。详见 [会话反馈与分组操作](docs/STUDIO.md#会话反馈与分组操作) 和 [本地定向开发记录](acceptance/development.md)。普通保存、导出和检查仍可分别调用。

单张自有图片可以从 [Studio 单图流程](docs/STUDIO.md#单图红线与灰模) 开始。示例在原图上锁定红线，生成有厚度的灰模，故意移动几何，再用物理显卡重新拟合、出图并重载。已有 MGB 和原生 JSON 工程共用编辑会话。验收支持成对棱柱和满足登记条件的静态实体，适用范围和实测数据见 [验收清单](acceptance/README.md)。

**Mandrel** 是一款运行在 Windows 上的三维建模与渲染工具（命令行工具：`mandrel`），专为 AI 智能体与自动化创作流程打造。

已有授权 MGB 需要保留蒙皮、动画和原始顶点编号时，从 [保真编辑与轮廓拟合](docs/STUDIO.md) 开始。局部重建用 `rebuild`，动画姿态审阅用 `review` 的 `pose`，穿插与间隙检查用 `collision`。运行 `mandrel studio --help`，或在 MCP 调用 `studio` 并传入 `{"commands":[{"op":"help"}]}`。从零建模、装配和正式导出见 [混合建模](docs/HYBRID.md)。

传统三维软件依赖人工用鼠标在复杂的界面里推拉点线面；而市面上的“一键 AI 生成 3D”又往往只能吐出结构模糊、零件粘连、像塑料玩具一样的粗糙模型。Mandrel 走的是另一条路：**把真正严谨的建模、装配、材质制作与拍照自检能力，变成 AI 可以精确调用、反复验证的命令行工具。**

---

## 它可以用来做什么？

- **多种创作方式自由混用**
  不只是写死一份静态配置文件——既能导入现成的基础模型继续打孔改装，也能写一段自动生成脚本批量搭出复杂结构；还能让智能体进入交互会话，看着渲染图直接点选画面上的位置，做局部开槽、雕刻划痕或更换材质，并把每一步操作完整记录下来随时重放。

- **精密机械与大型室内空间**
  支持零件开孔、倒角、车削、管路走线与关节配合，修改一处尺寸，相关联的螺丝、支架和管线会自动跟着到位。除单个零件与机械总成外，也能搭建带多层房间、走廊动线与天花板灯具阴影的完整室内空间。

- **自然的角色、衣物与毛发**
  不只是硬邦邦的工业零件，Mandrel 也能塑造平滑连续的生物形体、按真实版型自然下垂起褶的衣服、根根分明的毛发，支持结合参考照片校准五官轮廓，并导出带眨眼、呼吸和骨骼动作的角色模型。

- **拒绝“纯色塑料感”的自制材质**
  直接调用显卡把多层纹理、图案和手绘笔触合成为高分辨率表面细节——金属拉丝、磕碰掉漆露底、木材纹理、布料绒感以及生物鳞片与发光纹路，最终打包输出支持场景和动画的 `.mgb` 或保存静态几何的 `.mobj` 与材质 `.mmtl` 文件。

- **无界面后台出图，让 AI 自己“看图质检”**
  默认完全在后台运行，不需要弹窗或显示器，就能拍出正侧面全身照、房间内景照、剖面图和局部微距特写，帮助 AI 自己发现瑕疵并继续精修；如果你也想亲眼看看，一条命令即可打开实时预览窗口。

- **按需检测**
  使用 `check` 检查几何细节、材质差异和贴图统计，用 `check-alignment` 检查已保存模型的原图投影。检测失败会报告具体原因，不阻止另行导出。普通导出返回 `quality_status=not_checked`。有贴图配置但尚无烘焙目录时导出基础材质并返回 `textures=not_baked`。现有贴图损坏或过期时，请重新烘焙或显式排除贴图。

---

## 环境要求

- Windows 10 版本 2004 或以上、Windows 11。主渲染和烘焙要求支持 Shader Model 6 的 Direct3D 12 显卡及 D3D11On12。当前维护与验证使用 `--adapter hardware`。
- Rust 工具链（Rust 2024 edition，MSVC）与 Windows SDK。运行主渲染和烘焙时需要 x64 的 `dxc.exe` 和配套 DLL。默认使用 Windows Kits/10/bin 下最新的已安装版本。可通过 `MANDREL_DXC` 指定编译器的完整路径。

---

## 快速开始

### 1. 编译工具

```powershell
cargo build --release --locked
```

编译完成后，可执行文件位于 `target/release/mandrel.exe`。

### 2. 常用命令

以一份模型工程文件 `scene.json` 为例：

```powershell
# 查看当前工具版本号
mandrel --version

# 查看 Agent 指南和工程结构
mandrel skills
mandrel inspect scene.json

# 普通导出独立于检测。第二条显式排除贴图
mandrel export scene.json -o scene.mgb
mandrel export scene.json --without-maps -o geometry.mobj

# 可选检测。完整质量、几何与材质定义、全新 GPU 回读、单图对齐
mandrel check scene.json
mandrel check scene.json --geometry-only
mandrel check scene.json --adapter hardware
mandrel check-alignment expected.json scene.mgb

# 在物理 GPU 上生成高分辨率表面材质贴图
mandrel bake scene.json

# 在后台拍出多角度成品图或局部特写
mandrel render scene.json -o preview.png
mandrel render scene.json --view macro --part main_body -o detail.png

# 打开桌面窗口实时查看（数字键 1-5 与空格键可切换不同检查视图，Esc 退出）
mandrel preview scene.json

# 启动交互式服务，供 AI 智能体边看图、边点选修改模型与材质
mandrel mcp

# 导出带完整贴图与动画的标准三维模型文件
mandrel export scene.json -o output.mgb
```

---

## 仓库与进阶文档

- 本仓库**仅包含 Mandrel 工具本身**（核心源码、着色器、内置环境光资源与测试代码），不上传生成的 3D 模型文件、贴图缓存与构建临时目录。
- 文档总索引：[docs/README.md](docs/README.md)
- 混合建模与交互会话说明：[docs/HYBRID.md](docs/HYBRID.md)
- 材质图层、手绘与室内灯光说明：[docs/MATERIALS.md](docs/MATERIALS.md)
- 人像轮廓校准与照片投影说明：[docs/PHOTO_FIT.md](docs/PHOTO_FIT.md)
- 进阶曲面与透视相机参数说明：[docs/PARAMETRIC.md](docs/PARAMETRIC.md)
- 版本更新记录：[CHANGELOG.md](CHANGELOG.md)
- [Agent 操作指南](.agents/skills/mandrel/SKILL.md) 和 [工程开发约束与质量检测细则](AGENTS.md)。MCP 直接调用 `skills` 获取同一份说明。已打开原生项目后调用 `check`，单图文件使用 `check_alignment`。
