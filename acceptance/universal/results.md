# Mandrel 0.6.2 开发与验收结果

基线 `760c0e6`，本地 Windows x64 Release，物理设备 NVIDIA GeForce GTX 1050 Ti。验证程序 SHA-256 `c84052e6483ff96fd93db82ca87342ee0e11de0f23923811a87ee063f5e5ad83`。未发布标签，未执行远端 CI。机器可读的[逐任务结果](results.json)包含客户端与程序指纹、输入条件、操作数、时间、峰值工作集、模型及各视角指纹、分阶段状态、Windows 清单、整数审计、Meridian、预设、编解码及测量数据。大文件和原始日志保留于本地 `target`，不随代码库分发。

## 变更与操作

- `Cargo.toml`、`Cargo.lock`、`build.rs`、`src/{main,cli,guide,mcp,feedback}.rs`、`src/mcp/catalog.rs`、`src/studio{.rs,/alignment.rs,/discovery.rs,/overview.rs}`：共 124 个 Studio 操作；`capabilities`、`list_operations`、`describe_operation`、`describe_schema`、`list_parameters`、`list_examples`、`query_limits`、`query_supported_formats`、`scene_query`、`spatial_relation`、`estimate_effect`、`preview_operation`、`compare_revision`、`validate`。回放仅记录状态命令，错误附失败步骤和恢复建议。
- `src/quality_{gate,profile}.rs`、`studio/{native,tasks}.rs`：14 个质量预设。自定义规则和旧的 parts/gaps/axes 契约不再被原始笼、默认等级、固定材质组合和纹理门槛抢先拒绝。无 Profile 或 legacy 不降低原检查。简单资产可以正常生成和交付，开放三角面通过 Studio 编辑；不改变原生实体运算的不变量。
- `src/studio/{selector,selection,asset,glb,revision,stack,solver,heal,deform,blockout}.rs` 及 `glb/{operations,pose,rebuild,stream}.rs`：`selector_frame/query/apply/list`，`query_asset_capabilities`、`asset_edit`、`asset_fidelity`，`stack_add/edit/delete/duplicate/reorder/freeze/apply/query/compare/merge/restore`，`solve_constraints`，`diagnose_mesh`、`propose_repair`、`heal_mesh`，`move` 的 9 种 deform 动作。授权、选区、预算与重绑边界见[矩阵](../../docs/UNIVERSAL.md)。
- `src/{parametric,sweep,mesh,scene,edit}.rs`、`src/edit/{sculpt,refinement,metrics,schema}.rs`、`src/integer/model.rs` 及相关形状求值：有理曲面与曲线、变厚壳、螺旋、笔刷和局部网格工具。原有整数和定点路径延续。
- `src/{import,export,storage}.rs`、`src/studio/glb/exchange.rs`、`exchange/{policy,scene,static_mesh,texture,transaction}.rs`、`transaction/journal.rs`：格式大小写、策略、预算、预检、实际写入验证、恢复和报告。默认有序作业仍允许后续任务使用前项产物，整批事务则要求独立输入。
- `tests/universal_*.rs`、`src/parametric_tests.rs`、`src/integer/tests.rs`、`acceptance/universal/`、`.github/workflows/ci.yml`、`examples/universal/`、内置技能与专题手册。Windows 清单 `acceptance/tests.json` 补齐已经存在但未登记的 `single_view_native_reload_keeps_submillimetres` 和 `lattice::independent_roundtrip`；没有删项或跳过发现检查。

## 编译和测试

以最终相关源文件的最后一次执行计；同一项复验不重复计数。共 214 项 Rust 测试通过，失败 0，选中后忽略 0。未选中的其他测试不计为通过。**不是整仓 cargo test 结果**。外部工作流与像素检查另计。

| 组 | 通过 | 说明 |
|---|---:|---|
| 新集成 | 59 | asset 3、exchange 5、heal 7、quality 8、sculpt 6、selector 5、solver 13、stack 7、workflow 5 |
| 主程序定向单测 | 52 | 内核、布尔、参数曲面、MCP、交换、编解码、事务中断、公开示例解析 |
| 独立整数曲面 | 2 | 有理接缝及可变厚度，已有样条/格点/高度场 |
| 旧集成定向回归 | 17 | Studio 6、hybrid 5、continuation 2、agent_workflow 3、quality_gate 1 |
| Windows Release 清单 | 83 | 7 组全部发现且通过，未漏跑。`target/acceptance-60deb5f98dbd4c7ab4a06a782fc7bf17.json` |
| Meridian PBR | 1 | `exchange.py` 显式选中硬件专用测试；未用软件替代 |

`cargo check --locked`、`cargo build --release --locked` 通过。定向 `cargo clippy` 成功并报告 20 项告警；严格 `-D warnings` 不通过。剩余项为旧纹理编解码、`geodesic`、`graph_audit`、交换布局解析、`reverse`、`exr`、`visibility` 的优先级、分块迭代等提示，未禁用 lint。旧回归包含 WARP 路径（例如 hybrid 的 stdio_transaction_and_replay）；没有用其数据证明物理设备。硬件 `replay.ps1` 在 `target/review-hardware-beddb10573c6489d8dc54ea6c17fe52f` 完成 28 组独立回放。

```powershell
cargo check --locked
cargo clippy --locked --message-format=short -p mandrel --bin mandrel --test 'universal_*'
cargo build --release --locked
cargo test --release --locked --no-fail-fast -p mandrel --test 'universal_*' -- --test-threads=2
cargo test --release --locked -p mandrel --bin mandrel -- studio::discovery:: parametric_tests:: studio::glb::exchange:: mcp:: geometry_tests::closed_solids geometry_tests::bad_references --test-threads=2
cargo test --release --locked --bin mandrel-integer -- rational_shell_stores_join_and_variable_depth_in_nanometres spline_lattice_and_heightfield_storage
cargo test --locked --release -p mandrel --no-fail-fast --test studio --test hybrid --test continuation --test quality_gate --test agent_workflow -- preserve_shared_skinned_scene mcp_topology_and_rollback routed_socket_follows_parent mixed_row_stride_rejection reject_conflicts_and_unsafe_references remove_interior_preserves_survivors import_mesh_boundaries half_edges_and_brush_validation stdio_transaction_and_replay native_binary_has_only_integer_streams integer_scene_geometry profile_scale_contact_and_material_are_independent paths_follow_indexed_splits_and_reopen reject_puppet_and_eighty_thousand_triangle_sphere randomized_long_edit_replay negotiated_feedback_and_replay repair_auto_checks_action_and_ambiguity --test-threads=1
pwsh -NoProfile -File acceptance/check.ps1 -Release
pwsh -NoProfile -File acceptance/replay.ps1 -Adapter hardware
python -B acceptance/universal/client.py --exe target/release/mandrel.exe --out target/universal-062-final --seed 6202 --hardware
```

### 30 类任务

`target/universal-062-final/<编号>/` 保存设计、请求、实际 `model.mgb`、`session.json`、重放产物、每项报告及三个视角的灰模/遮罩/深度/ID PNG。30/30 几何、属性核对、重载、跨进程回放、硬件出图通过；partial、failed、unsupported、blocked_by_environment 各 0 项。510 次工具请求含 1 次预期非法输入拒绝，核对回滚后 1 次恢复。总任务墙钟 171.208 秒；最大进程工作集 243,171,328 字节（22）。**独立视觉评审 30 项 not_verified**，未使用未见留出集。

首轮 26 通过、2 部分通过、2 失败：桌椅的字面量参考缺少导出的参数元数据；细长放样未按截面变化匹配轴向采样。对照现保留相同参数元数据、独立计算几何；放样按尺寸与截面变化估计步数。未放宽长宽比或跳过场景、BIN 比较。另一个操作栈测试改为同时验证单侧拆分破坏前后对应时拒绝、改拆不同侧边时强制重新绑定。

### 精度、纹理和外部软件

```powershell
python -B acceptance/integer_binary.py target/release/mandrel.exe target/release/062-main-pe.json
python -B acceptance/integer_binary.py target/release/mandrel-integer.exe target/release/062-integer-pe.json
cargo rustc --locked --release -p mandrel-integer --bin mandrel-integer -- --emit=llvm-ir=target/release/062-integer.ll -Ccodegen-units=1
python -B acceptance/integer_audit.py --integer-ir target/release/062-integer.ll --output target/release/062-integer-ir.json
python -B acceptance/integer_binary.py target/release/mandrel-integer.exe target/release/062-single-pe.json
python -B acceptance/texture_codecs.py
$env:NODE_PATH=(Resolve-Path tmp/exchange-tools/node_modules).Path
$env:BLENDER='C:/Program Files/Blender Foundation/Blender 5.3/blender.exe'
$env:GODOT='C:/Program Files (x86)/Steam/steamapps/common/Godot Engine/godot.windows.opt.tools.64.exe'
node acceptance/presets.cjs target/exchange-zgldtpqa/plate.glb
python -B acceptance/exchange.py
node acceptance/meridian_validate.cjs target/exchange-eju_5pc3/meridian.glb
```

- 主程序 5,509,523 条、独立整数默认 443,915 条、单单元 386,364 条 PE 指令，浮点算术及转换均 0 命中。独立整数依赖及 IR 28 项 0 命中。与 0.6.1 保持同一审计范围，不含驱动、动态库、GPU 机器码。
- `target/codecs-0xheci2c`：13 个 KTX2 通过 KTX Software，2 份 Basis 通过 basisu，BC6H（两种）及 BC7 与 DirectXTex 相同；外部 UASTC 及其 Zstd 变体各 20,304/262,144 个样本差 1，ETC1S 无差。没有把有损编码标为无损。
- `target/presets-UDVdJV`：8 种 preset 的 GLB 校验 0 错误 0 警告，通道与绑定通过；Blender 5.3.1、Godot 4.8、Three.js r188 真实导入通过。未找到 Maya、3ds Max、Substance Painter、Unity Editor、Unreal Engine，5 项宿主导入未验证。
- `target/exchange-eju_5pc3`：Meridian 133 节点、71 网格、62 关节、49 动画通道、17 材质、548 访问器、6 张 4096² 贴图。GLB 二次导出逐字节相同，Khronos Validator 0 错误 0 警告。5,398,883 分量中 4,933,753 舍入，局部位置最大约 59.605 nm，动画时间最大约 79.473 ns。历史 GLB 与回读 GLB 的绑定/1 秒姿态、正面/材质分格四组 PBR 差异均 0；相对未舍入 MGB 正面变化 21/24 像素、材质分格 29/30，与 0.6.1 记录一致。没有覆盖原资产。

## 性能和未完成范围

`python -B acceptance/universal/performance.py target/mandrel-baseline-061.exe target/release/mandrel.exe target/universal-perf-062 --quick`。同机每组各 1 次；下表为毫秒，包含进程间通信，不具统计显著性。全部步骤纳秒和工作集在 `results.json` 的 `performance_quick` 内。

| 负载 | 查询 0.6.1 → 0.6.2 | 局部编辑 | 事务 | 导出 |
|---|---|---|---|---|
| 96 三角形 | 1.3013 → 0.5990 | 0.3582 → 0.3605 | 0.2743 → 0.2285 | 3.1078 → 3.5401 |
| 4 对象 | 0.4033 → 0.3402 | 0.2878 → 0.2192 | 0.1947 → 0.1602 | 2.6454 → 3.0556 |
| 64² 纹理 | 0.2669 → 0.2484 | 0.2246 → 0.2456 | 0.1809 → 0.1709 | 2.7493 → 2.4386 |

**未完成验收**：1 万/10 万/100 万面、100/1000 对象、2K/4K 配对测量已提供[客户端](performance.md)，未执行正式七组或显存测量，不能从小样本推断。完整 `cargo test`、全目标严格 Clippy、远端 CI、跨磁盘断电注入、外部独立留出与主观评审未验证。操作范围、专用结构限制和未实现项以 [UNIVERSAL.md](../../docs/UNIVERSAL.md) 为准；CLI、MCP、Studio 可直接运行的命令见 [AGENT_WORKFLOW.md](../../docs/AGENT_WORKFLOW.md)。
