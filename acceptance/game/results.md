# Mandrel 0.7.1 · 本地联合验收

Mandrel 从 `f640c390a97612fe21227734ce0d80db28e651d1` 加本次工作区修改构建，Release 主程序 SHA-256 `6398b9e1267bb28581bd32f3e36c8e263a763fe24edc8abab289465db2f336dd`。配套引擎的远端 main、授权检出和新编译的 SDK 均为 StrataWeave 0.2.0 `1577a884ef21bcb0c7c6bd713245291b7a7dbb8a`，未发现 0.2.1。引擎工作区另有未跟踪文件，未修改引擎。未使用旧安装包或模拟导入。

[生产数据](results-071.json)和[引擎测量](../interop/results-071.json)分开记录。前者使用静态清单，因此生产时的外部验证状态仍为 `not_verified`；后者才是独立 Schema、实际导入和运行时结果。见[复现命令](../interop/README.md)。本地原始数据在 `target/validation-071/interop-c/`，包括 `game/<案例>/commands.jsonl`、生产文件、独立参考值、`logs/sdk-samples.stdout`、引擎报告、预览和全部退出码。私有工具、清单、原始路径和构建目录不随公开仓库分发。

## 五类资产

五组均从原生项目生成、局部编辑并重开 MGB。基础和多场景 GLB 经 MGB 再导出逐字节相同。15 份基础、独立减面和最终 GLB 经 Khronos 2.0.0-dev.3.10 检查，0 错误、0 警告，另有信息项。5 份自动生成的 Sidecar 通过引擎正式 Draft 2020-12 Schema。`sw-asset` 对每组独立 GLB、完整 Sidecar 均验证成功。每组默认一个 Prefab 根，两级实例数相同，分别检查 0、10 米前后的相邻 binary32 数、恰好 10 米和 20 米，切换点选 Scene 1。

| 案例 | 网格实例 / 局部盒 | 展开三角形：基础 → LOD | 解码几何 B | 纹理 B | 引擎 CPU 预览覆盖像素 |
|---|---:|---:|---:|---:|---:|
| A 机械装配 | 23 | 4,792 → 2,316 | 375,852 | 0 | 16,409 |
| B 汽车 | 37 | 8,684 → 4,568 | 461,044 | 0 | 18,920 |
| C 人形角色 | 15 | 13,692 → 6,846 | 1,941,768 | 0 | 12,208 |
| D 多房间建筑 | 122 | 11,100 → 7,018 | 356,676 | 131,072 | 13,990 |
| E 四足动物 | 18 | 20,912 → 10,456 | 2,880,448 | 0 | 11,572 |

- 引擎和生产端逐级核对节点、Mesh、Primitive、纹理、材质绑定、骨架、蒙皮、形态、七项预算和世界 AABB。D 为静态双贴图，其他四组在绑定姿态及动画 0、0.0625、0.5、1、2 秒比对 SDK 世界矩阵、挂点、碰撞体和各图元首中末顶点。C 的 Morph 权重最大分量差为 0。世界顶点和 AABB 最大分量差约 0.803 µm，生产端 Studio 与引擎见证点最大分量差约 0.153 µm。数值容差按 binary32 运算链给出，离散计数、预算和关键帧时间精确比较。
- C/E 分别有 10/11 个盒绑定刚性关节。几何拟合与坐标转换是两组不同误差；B 的盒拟合最大双向表面采样误差仍为 0.4732 m，不是紧贴表面的物理代理。蒙皮混合或 Morph 不保证动态贴合。
- 实际 `inspect`、`benchmark --iterations 5` 和 `render` 通过。另测双件样例：两个 Prefab 根（含非均匀镜像）、5 类碰撞、挂点、锚点和两级切换，30 米时为 Scene 2、4 个实例、48 个提交三角形。
- 缺失源、坏节点、错误单位、错误坐标、未支持必需能力、越界 LOD、重复 Socket、预算超限、非法碰撞、未知字段和旧草案 11 个独立负例均被真实引擎拒绝，并核对 Schema 是否应拒绝及具体诊断。
- Mandrel 在物理 NVIDIA GeForce GTX 1050 Ti（DXGI `10DE:1C82`）上完成 10 张双级 D3D11 灰模、遮罩、深度和部件 ID 拼图，逐张核验回读指纹、覆盖和部件。`sw-asset` 是 CPU 预览，**引擎 GPU 资产渲染仍为 `not_verified`**。本验收为功能夹具，不是艺术质量门或物理仿真认证。

## 简化质量

同一半面数目标，按唯一网格计；误差单位为米。最大和平均值为原始点至保留代表点的距离，不等于曲面 Hausdorff 距离。轮廓为主轴投影采样。属性差、拒绝原因和动作采样见生产数据。

| 案例 | 目标 | 实际面数 0.7.0 → 0.7.1 | 最大位移 0.7.0 → 0.7.1 | 平均位移 | 轮廓偏差 | 采样姿态最大位移 |
|---|---:|---:|---:|---:|---:|---:|
| A | 1,756 | 2,460 → 1,756 | 0.080688 → 0.019145 | 0.002166 | 0.001324 | 0.019145 |
| B | 2,158 | 3,172 → 2,288 | 2.020000 → 0.710671 | 0.029083 | 0.025729 | 0.710671 |
| C | 6,846 | 6,846 → 6,846 | 0.195023 → 0.065893 | 0.004917 | 0.006532 | 0.067641 |
| D | 1,776 | 2,100 → 1,776 | 0.387772 → 0.132500 | 0.021988 | 0.005435 | 0.132500 |
| E | 10,456 | 10,456 → 10,456 | 0.185035 → 0.099558 | 0.004372 | 0.011835 | 0.099558 |

达标由 2/5 提升到 4/5。B 仍差 130 面，剩余候选受局部采样间距、极值、轮廓、拓扑和接缝等约束，不强制减面。另对 B 的 `base.glb` 设置 `{"ratio":0.5,"max_error_m":0.05}`，得到 3,240 面，最大和采样姿态位移均 0.046852 m，平均 0.003826 m，轮廓偏差 0.008023 m。生产应用应按误差选级，而不是只指定比例。D 的局部改材质会让不同 Mesh 共享 POSITION，已增加减面后复用流的回归。

## 本地验证与 CI

- 两个 Release 程序均为 0.7.1。`integer_binary.py` 检查主程序 5,795,118 和独立程序 445,271 条指令，浮点算术/转换均零命中，不覆盖驱动或 DLL。定向 Rustfmt、Clippy `-D warnings`、5 个 `game_*` 套件和 `universal_asset`、`universal_exchange`、`universal_workflow` 共 47 个集成测试通过，另有 13 + 2 个定向单元测试通过。
- [CI 设备分组](../README.md) 检查经过 20 个工作流、脚本和输入；解析 8 个 Job 和 21 段 PowerShell。普通 Runner 禁止设备创建；混合套件 90 个 CPU 用例通过，另有 9 项无设备相机拒绝。真实 GPU 组 22 + 2 项设备单测通过，混合套件 73 项中初轮 71 项通过，两个旧清漆断言按 RGB 通道与实际纹理绑定修正后分别复验通过。回放 28 项通过。Studio 6 帧、整数正交 16 帧、透视 30 帧、网格和深度 30 帧及 2 项越界拒绝通过。公开客户端 CPU 和物理 GPU 各抽测 1、2、5。
- [纹理配对复测](../../docs/PERFORMANCE.md)单独记录。未触发远端 GitHub Actions，未运行全仓回归或本地历史双设备资产。未配置受保护 Runner 或非默认分支推送时 GPU Job 为 skipped，不记通过。

---

# Mandrel 0.7.0 · 历史交付记录

Windows x64，Rust/Cargo 1.101.0，Windows SDK 10.0.26100.0 x64 DXC，物理 NVIDIA GeForce GTX 1050 Ti。基线为 0.6.2。完整数据：[五类场景](results.json)、[七组配对负载](../universal/performance-070.json)。生成模型、临时报告和编译产物留在本地 `target/`。未推送、未打标签。

## 问题与处理

- [Actions 53120806873](https://github.com/Scout22-Chappie/mandrel/actions/runs/53120806873) 和 [53111723475](https://github.com/Scout22-Chappie/mandrel/actions/runs/53111723475) 在 BPTC、raster 格式检查停止，[53080492290](https://github.com/Scout22-Chappie/mandrel/actions/runs/53080492290) 有 Clippy 失败。原单任务串联使后续结果缺失。修复已见格式和 lint 问题，拆为 format、static、binaries、cpu、exchange、legacy-direct3d、gpu。新物理 GPU 作业仅默认分支推送且配置 `MANDREL_WINDOWS_GPU_RUNNER` 时执行，不用 WARP 代替。解析了 YAML 七项作业和 16 个 PowerShell 块，未远程运行。
- 原资产能力描述无法代替某个补丁和具体目标的损失预检。现可试算并按 ID 授权。文件操作与会话撤销分开；原生参数工程与静态 Studio 预览仍不是同一存档。
- 原 `copy` 只复制单节点，无法复用子树。`instantiate` 保留父子局部变换和几何共享，运行时另有节点引用及挂点。首轮定向测试发现叶节点被写入 `children:null`、回滚建议依赖已不存在的活动场景，两处已修并复验。
- 原生布尔角点属性使用 Q 中叉积的平方作为分母，小面可能下溢。改用最大有向投影面积与宽整数比值，另处理相同输入和无重叠体积的差/交。厚度诊断复用面心弦长；不是连续最薄处证明。
- 交换端原有 glTF 数据通路，但缺独立游戏交付文件、资源统计和生产约束。新增独立 CPU 子模块，减少交换重排和无修改 MGB 保存的深拷贝，按源缓存父索引。未改 DirectX 主干。对几何、质量、交换、Studio、构建和验收做了模块与调用路径审阅，不声称对每行历史实现都完成独立审计。

## 编译与测试

`cargo build --locked` 和 `cargo build --release --locked` 均通过，两个二进制均报告 0.7.0。变更 Rust 文件 `rustfmt --edition 2024 --check --config skip_children=true`、定向 Clippy `-D warnings` 通过。按最终相关实现的去重结果，Rust 116 通过、0 失败、0 忽略：主程序 54，11 个集成套件 57，workspace 5。未选中的历史测试不计为通过。全仓 fmt、全目标 Clippy、全部历史 CPU/GPU 流程保留给 CI。

```powershell
cargo clippy --locked -p mandrel --bin mandrel --test 'game_*' --test operation_support --test modeling_tools --test universal_heal --test universal_workflow --message-format=short -- -D warnings
cargo test --release --locked -p mandrel --no-fail-fast --test 'game_*' --test operation_support --test modeling_tools --test universal_asset --test universal_exchange --test universal_workflow --test universal_heal --test universal_quality -- --test-threads=2
cargo test --release --locked -p mandrel --bin mandrel -- studio::discovery:: mcp:: studio::glb::header_tests:: parametric_tests::coplanar_contact visibility::dense_tile_batches compute::dxil_contract --test-threads=2
cargo test --release --locked -p mandrel --bin mandrel -- studio::glb::exchange:: csg::fixed_tests:: parametric_tests::boolean_source machining_tests::stock_and_angled machining_tests::manifold_difference --test-threads=2
cargo test --release --locked -p mandrel --test workspace -- scene_graph_history surface_matrix split_seam_skin_animation merge_reduce_bridge mirrored_pose_before_save --test-threads=1
python -B acceptance/integer_binary.py target/release/mandrel.exe target/release/070-main-audit.json
python -B acceptance/integer_binary.py target/release/mandrel-integer.exe target/release/070-integer-audit.json
```

主程序 Release SHA-256 `a99de20dd80628c0ff0916e44710f861c9829de3dc7ea6c412a0d0fa9405365a`，独立整数程序 `46f0558d46742d0bc86b928a9216430deb50cda950cecbae933e5037916b43a4`。链接映像分别检查 5,724,729 / 443,916 条指令，浮点算术和转换命中均为 0，不覆盖 DLL、驱动、GPU 机器码或第三方校验器。`capabilities` 与 `list_operations 0 128` 均为 126 项。`examples/universal/scene.json` 配合 `strataweave.json` 预演和发布的 5 个文件指纹一致，目标复读通过。对同一原生工程执行 `render --adapter hardware --view iso --size 256` 得 21,348 个前景像素；不是 GLB 引擎导入截图。

## 独立验收客户端

```powershell
npm install --prefix tmp/exchange-tools --ignore-scripts --no-audit --no-fund gltf-validator@2.0.0-dev.3.10
python -B acceptance/game/validate.py --exe target/release/mandrel.exe --out target/game-070-q
```

使用不存在的新输出目录；`--cases A B` 可选部分。`assets.py` 产生原生 JSON，D 的贴图由 CLI `swatch` 生成并由客户端绑定至 MGB；不下载模型或纹理。`validate.py` 通过公开命令导出、局部改材质、回读 MGB、核对实例分离、动作姿态、生成 GLB 与附加文件、复算碰撞和 LOD、重读预算并做 GLB → MGB → GLB。`audit.py` 独立读取每行，复算 binary32 最近偶数舍入；GLB 文本小数按半远离零还原到 Q 后要求与原分子完全相等，不能直接把最短十进制与二进制定点的无限精度有理值比较。`khronos.cjs` 校验主文件与 LOD。

| 资产 | 实例/盒碰撞体 | 唯一面 → LOD | 目标 | 最大代表点位移 m | 主 GLB 局部位置最大分量误差 nm |
|---|---:|---:|---:|---:|---:|
| A 多级机械装配及转轴 | 23 | 3,512 → 2,460 | 1,756 未达 | 0.080688 | 5.603 |
| B 共享车轮、活动门、玻璃和车灯 | 37 | 4,316 → 3,172 | 2,158 未达 | 2.020000 | 112.129 |
| C 服装、六材质、17 关节和 Morph | 15 | 13,692 → 6,846 | 6,846 达到 | 0.195023 | 59.128 |
| D 双贴图多房间及重复陈设 | 122 | 3,552 → 2,100 | 1,776 未达 | 0.387772 | 381.470 |
| E 自定义四足骨架及动作 | 18 | 20,912 → 10,456 | 10,456 达到 | 0.185035 | 51.880 |

5/5 场景完成，主 GLB 往返逐字节一致。10 份 Khronos 校验 0 错误、0 警告，有信息项，详见 JSON。MGB 当前编辑状态与保存复读的采样姿态误差均为 0 mm，GLB 动画时间最大误差均为 0 ns。保留行按整组属性而非独立通道比对。五项均有减面，**只有两项达到一半目标**；未指定距离上限的 B 最大代表点位移约 2.02 m，不能据此认定外观合格，生产应指定 `max_error_m`。碰撞体采样误差和详细计数见结果文件。这里的角色是功能测试夹具，不是通过旧版角色质量门或独立美术评审的交付角色。

[性能结果](../../docs/PERFORMANCE.md)：七组各测一对；百万面 CPU 流程 377.621 → 349.759 ms、1,000 对象 532.041 → 310.698 ms。2K/4K 物理传输更慢，均逐位保持。未进行整场重烘焙或 GPU 同步优化的性能认证。

## 文件与未验证范围

- 构建与入口：`Cargo.toml`、`Cargo.lock`、`build.rs`、`.github/workflows/ci.yml`、`src/{cli,main,guide,mcp,studio}.rs`、`src/mcp/catalog.rs`。
- 内核、质量和 Studio：`src/{solid,parametric_tests,quality_gate,contact}.rs`，`src/studio/{asset,blockout,contracts,discovery,glb,heal,native,overview,revision,support}.rs`，`src/studio/glb/{operations,stream}.rs`、`operations/{builders,refine}.rs`。
- 交换：`src/studio/glb/exchange.rs`，其同名目录下 `{budget,collider,game,lod,policy,scene,target,tests}.rs`、`collider/{fit,hull,mesh,source}.rs`、`lod/{compact,topology}.rs`。
- 格式与 lint：`src/{exr,geodesic,graph_audit,visibility}.rs`、`src/studio/reverse.rs`、交换 `static_mesh.rs`、`texture/{basis,basis/uastc/fit,gpu_file,bptc,bptc/fit,bptc/tests,raster/bmp,raster/tests,raster/tiff}.rs`。
- 公开测试及样例：`tests/{game_budget,game_collision,game_lod,game_target,modeling_tools,operation_support,universal_heal,universal_workflow}.rs`、`examples/universal/strataweave.json`、`acceptance/game/`、`acceptance/universal/{performance.py,perf_gpu.py,perf_scale.py,performance-070.json}`。
- 手册：`README.md`、`CHANGELOG.md`、`docs/UNIVERSAL.md`、`docs/OPERATIONS.md`、`docs/EXCHANGE.md`、`docs/ASSET_EDITING.md`、`docs/STUDIO.md`、`docs/GAME_ASSETS.md`、`docs/STRATAWEAVE.md`、`docs/ASSET_COMPATIBILITY.md`、`docs/PERFORMANCE.md`、`acceptance/README.md`。

未发现正式协议或可用的 StrataWeave 导入程序。5 份文件均通过草案检查，A/B/D 报告变换或共享引用，B 另有透明和发光，C 有权重动画；E 无已识别限制也不算导入验证。见[契约](../../docs/STRATAWEAVE.md)。未实现任意拓扑全局四边重建、通用体素重网格、任意动态层级复制或无损跨拓扑属性重投射。旧命令输出的所有条件与全部外部宿主未逐项验证，范围见[兼容矩阵](../../docs/ASSET_COMPATIBILITY.md)。
