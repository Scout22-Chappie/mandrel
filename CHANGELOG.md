# Changelog

本项目采用语义化版本号（[Semantic Versioning](https://semver.org/lang/zh-CN/)），仅记录 `Mandrel` 工具与引擎内核的演进。
日常新增功能与重要修复统一追加到下方的 `## [Unreleased]` 节，仅在正式打 GitHub `vX.Y.Z` 标签发布时归入对应版本节。

## [Unreleased]

## [0.1.0] - 2027-01-02

### 圆角编辑与装配接触
- [圆角操作](docs/FILLET_REPAIR.md)支持修订绑定检测、曲率和法线分析、保持拓扑修复、局部重建、变径、角点过渡与候选预演；支持平面支撑缺轨恢复、跨图元与不同变换节点联合重建、曲面支撑 G2、跨材质交汇盘、共享实例隔离、可复用局部窗口、角点自适应细分与提交前外部碰撞/间隙检查。修复镜像节点误报共享顶点自交与 UV 边界插值舍入偏移。附[定向验收](acceptance/fillet/results.md)、[扩展验收](acceptance/fillet/extended/results.md)、[装配实测](acceptance/fillet/assembly/results.md)及 [R5 球角 0.01 mm 精度验收](acceptance/fillet/precision/results.md)。
- 加快原生装配接触、悬空检查与 Studio 多实例间隙查询，保留远距离显式配合约束。

### 通用资产生产、游戏交付与交换管线
- StrataWeave 交付采用[正式 v1](docs/STRATAWEAVE.md)，使用 `node_bindings`、明确米数和同文件 Scene 定义 LOD，碰撞体为局部附件，预算区分解码资源与每级展开；`validate-target` 支持版本化清单与真实 `sw-asset`，独立记录静态能力、导入、运行时与显卡证据。
- 新增面向具体资产与命令的操作预检、属性/成本报告、严格保存授权、受约束多级 LOD（含姿态采样、轮廓与属性变化及停止诊断）、六种碰撞体、索引压缩和平台预算，范围见[游戏资产](docs/GAME_ASSETS.md)、[兼容矩阵](docs/ASSET_COMPATIBILITY.md)、[性能测量](docs/PERFORMANCE.md)及[五类资产验收](acceptance/game/results.md)。
- CLI、MCP 与 Studio 共享操作发现与参数 Schema，新增分页场景、空间关系、组合选区、选区变形、非破坏式操作栈、参数约束求解、属性编辑与保真检查、预算修复、非均匀有理曲面与变厚壳、螺旋线、子树实例化、增厚、填孔、阵列、局部减面与长边细化。范围见 [docs/UNIVERSAL.md](docs/UNIVERSAL.md)。
- 引入基于 MGB 的场景交换与纹理批处理管线，CLI、Studio 和 MCP 共享 GLB、glTF、OBJ/MTL、STL、PLY 支持与 UDIM/材质通道重组；支持 DDS、KTX2（BC6H/BC7、Basis Universal UASTC/ETC1S 与超压缩）、EXR 扫描线压缩及 PNG、BMP、TGA、TIFF、RGBE 交换。见 [docs/EXCHANGE.md](docs/EXCHANGE.md)。
- [Windows CI](acceptance/README.md) 移除软件光栅化执行路径，拆分 CPU、无设备编译、公开协议与受保护物理显卡分组，私有引擎[单独联调](acceptance/interop/README.md)。

### 整数与定点内核、渲染、材质与烘焙
- 引入 Q127.128 定点数学库、`mandrel-nm-1` 资产契约、独立整数包 `mandrel-integer` 与 [MGB 整数场景容器](acceptance/mgb.md)；几何、布尔内核、参数表达式、截面、碰撞、蒙皮、主渲染/烘焙及 Studio 离屏预览迁移至整数与定点算术，Windows CI 对 Debug/Release 两个可执行文件执行浮点指令审计。详见[整数路径与验收](docs/INTEGER.md)、[迁移记录](acceptance/fixed.md)及[零浮点复验](acceptance/zero-fp.md)。
- 主材质与烘焙使用 DXC 与 Direct3D 12（通过 D3D11On12 共享离屏纹理），支持 16 位 PBR 烘焙、可选[线性图集和成片](acceptance/rgba.md)（RGBA32F / HALF / PNG16 / PNG8）、物理 GPU 分条烘焙、设备会话复用与着色器缓存；新增双层清漆、跨尺度装配分区 AO、顶灯阴影、GGX 多重散射能量补偿、OpenPBR `F82` 色偏、真各向异性 GGX、薄板折射与减反镀膜、高分辨率分层程序灯棚及 `furnace`/`anisotropy` 诊断通道。
- 支持沿面笔画 `surface_stroke`（Q31.32 窗口链与绕直角/凹口沿面最小距离）、可见表面路径投射、多通道接缝测量、锁定相机纹理复核与原生骨骼角色工作流；`preview` 支持 `--fps` 上限（1～240，默认 60）及静止等待。
- 开发、测试、发布及基准构建关闭 ThinLTO，发布版启用 256 个代码生成单元与增量编译，保留单单元 `reference` 配置。见[增量构建验证](acceptance/incremental.md)与[性能实测](acceptance/performance.md)。

### Studio 保真编辑、单图流程与按需质量检测
- 新增独立 GLB/MGB 保真编辑会话、单图红线/蓝线标定拟合、可控深度纠偏、局部增删顶点与属性/蒙皮/Morph 传递、旋转体/扫掠/放样/控制笼/笔刷、缺陷修复、动画姿态审阅与碰撞检查，以及 MCP 按连接协商反馈与分组操作。见 [docs/STUDIO.md](docs/STUDIO.md) 与 [docs/HYBRID.md](docs/HYBRID.md)。
- 质量检测改为按需执行：普通建模、查看、烘焙、渲染与导出不以检测为前提；`mandrel check`（支持预设与自定义 Profile）与 `mandrel check-alignment` 独立执行；CLI 与 MCP 内嵌同一份 `skills` 指南。
- 初始基础能力：Windows 原生 Direct3D 11/12 离屏渲染与 GPU 烘焙内核、参数化机械造型与布尔/机构求解、有机/角色管线（SDF 重拓扑、XPBD 布料、毛发卡片、地标形变、骨骼蒙皮）、Rhai 脚本混合建模与声明式 GPU 材质图。
