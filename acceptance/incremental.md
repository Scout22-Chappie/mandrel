# Mandrel 0.5.3 日常增量构建

## 日常命令

只修改主程序时执行 `cargo build --release --locked --bin mandrel`。要同时更新两个程序时执行 `cargo build --release --locked`。共享的定点、光栅化等源码变动后，请按需构建两个目标。开发时保持相同的 profile、features、target、编译器版本和 Cargo 目标目录。切换到 `cargo native` 会使用单独的 dev 缓存。该命令只适用于本机。

首次采用新的 LTO 设置会重编受设置影响的依赖。无需清空 target。默认 Release 仍按三级优化、通用 x64、原 panic 和数值语义构建。开发、测试、发布、单单元 `reference` 与 PGO 均关闭 ThinLTO。仅保留单独指定的 Fat LTO 实验。0.5.2 的历史数据见[前次报告](performance.md)。

## 为什么一段文本要 77 秒

在上一轮的真实 Release 增量目录中，`thin-lto-past-keys.bin` 和 32 份 `*.pre-lto.bc` 仍然存在。技能文本更新后，31 份位码保留了旧时间，只有一份更新。全部 32 个 `.o` 却都在本次编译中重写。最后一个目标文件在位码更新约 65 秒后才完成。旧 `llvm-nm --demangle` 还显示，包含入口的同一目标里有 UV 和拟合函数。原因包括以下几项。

1. `include_str!` 使技能文件成为 Rust 编译输入。原来的根模块常量同时供入口和 MCP 使用。文本修改会触发主程序 crate 的增量编译。
2. Cargo 默认的 `lto = false` 仍允许 rustc 在同一 crate 内做局部 ThinLTO。优化阶段跨单元导入会使未改动位码对应的目标文件也需要重新生成。32 个单元的划分较粗，多个无关模块共用单元。用原工作区副本再次仅改文本，确认 1 份位码变化、32 个对象重写，其中 25 个内容变化。
3. 这是一个大二进制 crate。主程序 depfile 原来有 161 个 Rust 源文件，普通 Rust 模块没有独立的 Cargo 编译边界。CLI、MCP、发布和批量渲染还为同一长解析函数生成了三种迭代器特化。单纯移动文件不能阻止跨单元重新优化。

新配置显式设置 `lto = "off"`，同时将 Mandrel 包 Release 的代码生成单元上限调至 256，保留增量编译。测试和本机开发命令也显式关闭局部 LTO。src/guide.rs 只提供内嵌技能和 CLI 帮助的静态引用。src/mcp/catalog.rs 独立维护工具描述和 schema。src/cli.rs 的大型解析器共享一个借用的迭代器入口，保留惰性读取及报错顺序。经符号表检查，新版只有一份 parse_args 和两份只读文档符号。

没有新增依赖、构建脚本、运行时文档路径或额外动态库。没有把主引擎改成两个程序共同依赖的库，以保持独立整数程序的编译边界。保留现有烘焙及着色器实现的内容指纹。修改 fixed.rs 时，除算法所在单元外，烘焙键依赖也应正常更新。

## 同机实测

2027-01-01，Windows 11 Pro 26300，i7-6800K，12 逻辑线程，约 16 GiB RAM。Rust 1.101.0 4fe83d837，LLVM 23.1.8，x86_64-pc-windows-msvc。对照源为本机冻结的 0.5.2 工作区，包含先前未提交功能。两组使用相互独立的临时目录、相同任务和 `cargo build --release --locked --bin mandrel -v`。墙钟从启动 Cargo 到进程成功退出，包含链接，未计文件哈希和构建后的功能验证。每项重编只变更一个输入。第二轮反向编辑，最后恢复副本原文。每轮都在上一次进程及其子进程退出后进行。

| 单一变更 | 原版秒 | 新版秒，正向 / 反向 | 目标重写数，旧 → 新 | 耗时减少 |
|---|---:|---:|---:|---:|
| SKILL.md 追加一行 | 70.29 | 9.40 / 9.50 | 32/32 → 1/256 | 86.6% |
| CLI 未知命令消息 | 69.06 | 11.49 / 11.10 | 28/32 → 2/256 | 83.6% |
| 网格长宽比比较改用等价表达式 | 71.43 | 9.79 / 9.96 | 32/32 → 1/256 | 86.2% |
| Q 乘法零值判断交换两个无副作用条件 | 72.80 | 11.91 / 11.34 | 31/32 → 2/256 | 84.0% |

耗时减少按新版两轮均值与原版一次同输入结果计算。此前 77.898 秒来自另一次真实内嵌文档编辑。新旧版独立目录首次构建分别为 168.63、188.43 秒，包含依赖构建。无改动时两版均约 0.35 到 0.37 秒。实际工作区同时构建两个 Release 程序用时 150 秒，包含因配置切换而重编的依赖。新版本机开发命令首次执行为 110 秒。没有将首次构建或无改动命中计为源码增量加速。

以上是小样本，不能代表全部改动。技能文本反向编辑时，从写入到新对象落盘约 6.9 秒，随后到 Cargo 退出约 2.6 秒。这个时间窗包含编译器前端、读取与写入增量查询图和链接等工作，并非单独的链接器计时。目标文件复用后仍需处理约 188 MB 的依赖图和 95 MB 的查询缓存。修改公共类型、泛型签名或 features 可能失效更多单元。关闭跨单元优化也可能影响运行速度，同一套 5 次热渲染样本的 P50 从 41.53 ms 变为 47.43 ms。这里按构建时间选择配置。

## 功能与精度检查

- 每次测量验证实际 CLI 文本、MCP 的两种文本响应以及同一圆柱工程的检查结果。旧版与新版所有步骤的检查输出 SHA-256 相同。真实工作区还逐字节对照了帮助、技能、错误消息和工具列表。
- 5 项定向单测通过，包含解析器惰性和错误优先级、技能和工具目录、定点差分与原公式、增量修订对照。修改过的 Rust 源文件通过定向 rustfmt，两个二进制目标通过严格 Clippy。
- 实际生成 133 份独立整数程序 LLVM 文件。将所有单元原文拼接后运行现有 integer_audit.py，源码和 IR 零命中。默认 PE 394688 条指令，integer_binary.py 零浮点算术命中。CI 单单元 IR 和 PE 也通过。主程序仍有历史命中，350 → 348，完整主程序的零浮点审计仍未通过。
- 72 项整数实体、6 个损坏探针、11 个相机负例及 48 项 CLI、MCP 和独立整数入口回放满足预期。GTX 1050 Ti 硬件核对正交、透视和深度图共 76 帧。对照上一版 Release 的 83 次 MCP 响应，结构化结果相同。10 份 MGB 和 19 张 PNG 的 SHA-256 相同。未运行 WARP 或全仓 CI。
- 实现涉及 Cargo.toml、Cargo.lock、.cargo/config.toml、src/main.rs、src/guide.rs、src/cli.rs、src/mcp.rs、src/mcp/catalog.rs 和 src/publish.rs。测试脚本为 acceptance/incremental.py。同步 README.md、CHANGELOG.md 与本文。数学、几何、HLSL、烘焙键及既有验收脚本未改。

## 复测

在仓库根目录运行。目录必须尚不存在。脚本只在新副本内编辑，记录每次构建日志、重写目标数量、内容变化数量和输出摘要。脚本不删除原目录，不修改日常工作区。原始快照是本机数据，其他机器复测前需要对应的 0.5.2 工作区。

```powershell
python -B acceptance/incremental.py tmp/measure-new --rounds 2
python -B acceptance/incremental.py tmp/measure-old --source tmp/inc-start
cargo test --locked --bin mandrel --features hardware-tests -- embedded_guide_tests perf_revisions_match_full_build perf_exact_paths integer_products_quotients_and_storage --test-threads=1
cargo clippy --locked --bin mandrel --bin mandrel-integer --features hardware-tests -- -D warnings
cargo build --locked --release
python -B acceptance/performance.py target/release/mandrel.exe tmp/measure-paired --gpu --geometry --compare tmp/perf-delivery/report.json
```

本机原始记录包括 tmp/inc-start/objects.csv、tmp/inc-old/results.json、tmp/inc-new/results.json、tmp/inc-units.csv、tmp/inc-default-ir.json、tmp/inc-default-pe.json、tmp/inc-main-pe.json、tmp/inc-paired/report.json 和 tmp/inc-paired/changed.json。
