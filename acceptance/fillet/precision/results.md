# 0.7.5 · 跨节点联合编辑与 0.01 mm 角点验收

## 结果

| 夹具及命令 | 上轮弦高 mm | 本轮 mm | 角点面 | 拆分边界边 | 判据 |
|---|---:|---:|---:|---:|---|
| [原三材质 R5](sphere.json) | 0.14192189 | 0.00968085 | 648 | 24 | [球面三角形极值](sphere-report.json) |
| [三节点 R5](cross.json) | — | 0.00968085 | 648 | 24 | [重载后的实际极值](cross/report.json) |
| [双材质 Hermite](corner.json) | 0.04049994 | 0.00840640 | 60 | 8 | [边及内部采样](corner-report.json) |

原样件直接使用 [0.7.4 的两个输入](../assembly/results.md)，放开固定分段并明确增面预算。Hermite 的值是边四分点、中点、四分之三点及面重心与目标曲面距离的采样最大值，不是全域证明。球面极值覆盖角点内每个三角形的完整区域，不包含未重建的远端圆柱截面。

## 独立验收

[三节点原始 MGB](cross/source.mgb) 包含平移、父子矩阵、镜像和非均匀缩放。合计 156 次自适应拆边；24 个邻面重划为 48 面，与 648 面球角合计新增 696 面。325 个新几何点对应 348 个属性行。旧点移动和删除均为 0。`after.audit.max_seam_gap_mm` 和自交数均为 0，`asset_fidelity.strict_ok` 和 `lossless_save` 均为真。

对[保存并重载的 MGB](cross/repaired.mgb)，测试使用世界原点、R5 真值，按原节点变换及实际存储的点，以 Gram 矩阵求各三角形内部最近点并检验三条有限边；最远点取三个顶点。逐边检查反向配对，含与相邻圆柱的接口。最大误差 0.009680848599043761 mm。另以有理数直接解码 MGB 的 256 位整数，验证 648 个球角三角形完整的半径平方区间均落在 [4.99², 5.01²] mm²。

NVIDIA GeForce GTX 1050 Ti，D3D11 FL 11_0，Debug Layer 开启，384×384。两次输出的 22 个 PNG 和重建 MGB 分别逐字节相同。查看[原始线框](cross/before_wireframe.png)、[重建线框](cross/after_wireframe.png)、[反射条纹](cross/after_zebra.png)和[金属高光](cross/after_metal.png)。热图仅覆盖第一条入射带，不用于球角弦高判定。

## 复现与负例

三组命令均由 CLI 和 MCP `studio` 实跑，`action` 一致，均已提交且严格保真通过。对 `cross.json` 第三条命令分别增加 `segments:2`、改为 `max_segments:2`、将预算缩为 `max_added_vertices:30,max_added_faces:72`，MCP 分别返回 `fillet_precision_exceeded`、`fillet_budget_exceeded`、`fillet_budget_exceeded`，均 `session_rolled_back`。另验证镜像主节点、真实自交、存储量化之外的物理间隙、共享实例隔离、蒙皮与 Morph、命名选区、预演、撤销重做和历史重放。未验证不同节点在任意动画姿态下始终连续。

```powershell
$env:MANDREL_FILLET_CROSS = 'target/fresh-cross-gallery'
cargo test --locked -p mandrel --features hardware-tests --bin mandrel --test fillet_protocol --test studio --test universal_quality --no-fail-fast -- fillet_ published_examples_are_accepted_by_the_command_parser preserve_shared_skinned_scene rebuild_pose_review_and_collision mcp_topology_and_rollback rebuild_transaction_and_lock_guards folding_morph_self_collision coincident_shells contract_without_grade actual_mesh_checks mirrored_tight --test-threads=1 --nocapture
cargo test --locked -p mandrel --features hardware-tests --no-fail-fast --test operation_support --test universal_workflow --test universal_heal --test universal_asset --test game_collision
cargo test --locked -p mandrel --features hardware-tests --bin mandrel -- fillet_window_million fillet_window_multi_million fillet_assembly_large --ignored --test-threads=1 --nocapture
mandrel studio acceptance/fillet/precision/cross.json
mandrel studio acceptance/fillet/precision/sphere.json
mandrel studio acceptance/fillet/precision/corner.json
```

第一组 101 单测、8 集成通过；第二组 29 项通过。第三组直接运行同次构建的单测二进制，3 项通过。总计 141 项，不计重复回读。双图元 1,000,020 面窗口 56 面，首查 384.766 ms、复用 2.548 ms、修复 148.997 ms、重建 174.573 ms。4096 实例最近间隙检测穷举 843.040 ms，索引首次 82.628 ms、缓存 0.203 ms。单次定向运行，Windows x64，测试配置。复现时使用全新输出目录。
