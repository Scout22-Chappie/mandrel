# 资产能力与证据

`implemented` 仅表示列明的路径有实现，执行范围以[本轮记录](../acceptance/game/results.md)为准；`partial` 有适用条件，`experimental` 是采样或近似结果，`unsupported` 无此路径，`not_verified` 未取得对应环境或本轮证据。历史检查见 [0.6.2](../acceptance/universal/results.md)。以下不是逐行安全审计、全仓测试或所有格式组合的认证。

| 范围 | 状态 | 接口与边界 |
|---|---|---|
| 已有圆角 | partial | [圆角工具](FILLET_REPAIR.md) 支持跨节点条带和角点、局部窗口、边界联动细分、拟合曲面 G2 及外围检查。非多项式补片误差按采样报告，不保证独立节点在动画中仍相接。[精度及硬件验收](../acceptance/fillet/precision/results.md) |
| 原生 JSON | partial | `native_open/edit/save` 静态参数化工程，预览只投影几何；完整蒙皮、动画、材质交付用原生 `export`，不是把静态预览当主档 |
| MGB | implemented | 定点主档、稀疏局部写入、按需分离、回读保真。删除源行、整数舍入、自定义属性重建等仍须核对损失 |
| GLB/glTF | implemented | 保留节点/共享网格、双 UV、切线、颜色、蒙皮、Morph、动画。交错/稀疏输入展开，binary32 边界实测；未知扩展拒绝。普通转存范围大于 Studio 编辑范围 |
| OBJ/MTL、STL、PLY | partial | 静态几何，按米；格式不承载的姿态、层级、材质或属性不承诺无损。OBJ 多边形重排，STL 无 UV，PLY 属性子集见 [交换](EXCHANGE.md) |
| 操作支持与恢复 | partial | `query_operation_support` 汇总范围、属性、资源和能力；可预演命令隔离试算，结构性判断不是实际执行。`preview_operation`、`compare_revision`、`validate`、`diagnose_mesh`、`propose_repair`、`heal_mesh`、`asset_fidelity` 分工。旧操作的完整模式约束和嵌套输出未全部形式化 |
| 变形和拓扑 | partial | Studio `mesh_edit` 增厚、网格填孔、桥接、挤出、内插、倒角、平面插环、细分、局部减面、长边重网格、镜像、阵列；`move` 曲线、投射、比例编辑；原生 FFD、布尔、细分。详见 [Studio](STUDIO.md) |
| 退化与修复 | partial | 精确分离或共面触碰的差/交判定、同索引重合实体、宽整数切面插值；非流形扇、缝、绕向、自交、孔洞与维修预算。任意相切或混合尺度的鲁棒布尔无保证 |
| 薄壁 | experimental | 原生 Profile 和 Studio `diagnose_mesh.thresholds.min_wall_mm` 在闭合定向面上测内向面心弦长，列出 `thin_walls`；开口或无可靠命中拒绝，不能证明连续最薄处 |
| 实例 | partial | 模板、静态子树实例化、节点覆盖、共享几何和局部编辑；动态层级可转存，非任意骨架复制器 |
| 运行时预算、索引优化 | implemented | 无需 GPU，按实例提交量和去重驻留流分别统计，估算不代替驱动实测；索引缩窄不移动顶点 |
| LOD | partial | 约束折叠、多 Scene 与独立文件；局部代表点、轮廓和动作采样误差，不保证达到目标面数 |
| 碰撞体 | experimental | 六种形状，默认姿态；误差为采样，不是连续保守界 |
| PBR 交换 | partial | glTF 标准材质、MASK/BLEND、双面、ORM、法线、发光、清漆、透射、IOR、光泽、各向异性、纹理变换、采样器、Basis 等保留。扩展转存不保证每种宿主或预设正确渲染 |
| DirectX | partial | D3D11 传输、D3D12 计算与 D3D11On12 保持单一离屏主干。CI 禁止 WARP，历史本地双设备用例不计入物理验收 |
| StrataWeave | partial | [正式 v1](STRATAWEAVE.md) 单 GLB 多场景、Prefab 放置、局部附件、解码及展开预算。[联调](../acceptance/interop/README.md) 单列 Schema、导入、运行时和硬件状态；仅保留数据的材质扩展不属完整渲染支持 |
| 仅特定资产或工作流 | partial | `meridian_pbr` 限历史贴图和角色；human、species、hair 与单图认证条件只属于各自路径，不是通用交换前置条件 |
| 不支持 | unsupported | 未知扩展或压缩几何重写、任意拓扑无损属性重投射、通用自动四边形重拓扑、跨文件任意装配合并、FBX/USD/Alembic。不能以同名查询或可解析字段当作完整处理能力 |

## Agent 使用顺序

创建或读取 → `query_asset_capabilities` → `query_operation_support`（传具体命令和目标格式）→ `preview_operation` → 明确提交 → `diagnose_mesh` 定位 → `propose_repair` → 按修订提交 `heal_mesh` → `compare_revision` → `asset_fidelity` → `save` → `convert --dry-run` → 严格交付并重新 `open` → 比对属性及姿态。原生可另用 `check` 和 `validate`。文件作业不在会话撤销栈内；保留原始 JSON、MGB 与贴图。见 [工作流](AGENT_WORKFLOW.md)、[操作发现](OPERATIONS.md)、[游戏资产](GAME_ASSETS.md)。
