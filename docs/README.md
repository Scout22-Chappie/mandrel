# Mandrel 文档索引

本目录集中存放 Mandrel 的专题指南、协议规范、能力矩阵与性能测量文档。

## 工作流与能力总览
- [自主编辑工作流](AGENT_WORKFLOW.md) — 从空会话到交付的公开命令示例
- [资产能力与证据矩阵](ASSET_COMPATIBILITY.md) — 能力状态与边界范围
- [通用三维资产生产能力矩阵](UNIVERSAL.md) — 公开能力划分与验证状态
- [操作发现与几何测量](OPERATIONS.md) — 命令发现、Schema 查询与空间测量
- [质量配置与按需检测](QUALITY_PROFILES.md) — Profile 规则与测量证据

## 建模、编辑与修复
- [Studio 保真场景编辑与标定审阅](STUDIO.md) — 单图红线、灰模、保真编辑与审阅
- [混合建模与交互会话](HYBRID.md) — 原生 JSON/Rhai 工程与混合建模入口
- [已有资产的局部编辑](ASSET_EDITING.md) — 局部窗口、跨节点编辑与属性保真
- [已有模型圆角识别、修复和重建](FILLET_REPAIR.md) — 圆角检测、分析、修复与角点重建
- [Studio 非破坏式操作栈](NONDESTRUCTIVE.md) — 局部求值链、分支与重放
- [原生参数与装配约束](CONSTRAINTS.md) — `solve_constraints` 参数与装配求解
- [参数曲面、变形与舱内摄影](PARAMETRIC.md) — 扫掠、放样、车削与透视摄影
- [自建人像与标注拟合](PHOTO_FIT.md) — 原生人像数学模型与标注拟合

## 材质、整数内核与交付交换
- [材质图、16 位烘焙与工业金属光学](MATERIALS.md) — 程序化材质图与 PBR 烘焙
- [整数建模与验收](INTEGER.md) — `mandrel-integer` 与 `mandrel-nm-1` 定点/整数管线
- [资产交换与格式矩阵](EXCHANGE.md) — GLB、glTF、OBJ、STL、PLY 与纹理编解码
- [游戏资产生产](GAME_ASSETS.md) — 受约束 LOD、碰撞体、实例与平台预算
- [StrataWeave 正式 v1 协议](STRATAWEAVE.md) — `strataweave.asset.v1` 交付与校验
- [性能与精度测量](PERFORMANCE.md) — 配对性能测量与 2K/4K 纹理传输复测

## 仓库入口与验收
- 仓库总览：[README.md](../README.md)
- 变更日志：[CHANGELOG.md](../CHANGELOG.md)
- Agent 工程约束：[AGENTS.md](../AGENTS.md)
- 定向验收与实测记录：[acceptance/README.md](../acceptance/README.md)
