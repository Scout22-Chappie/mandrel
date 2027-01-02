# Mandrel 0.5.4 的 Windows x64 浮点指令审计

本地基线为 ab61aeb74af13bf2bdc58ef818721e0519c5d8a8 上已有修改的 0.5.3 工作区。该提交本身不含全部修改。基线源码、清单和可执行文件副本保存在本机 tmp/zero-start。机器为 i7-6800K、16 GB 内存、GTX 1050 Ti，显示驱动 32.0.15.8278。工具链为 rustc 1.101.0 (4fe83d837)，LLVM 23.1.8，x86_64-pc-windows-msvc。

## PE 实测

使用未修改的 integer_binary.py 调用 MSVC dumpbin。下表覆盖最终链接到各 EXE 的代码和静态库。数值是反汇编中的静态指令条数。审计包含算术、比较和转换，允许 SIMD 搬运、逻辑掩码和重排。动态 DLL、驱动以及 GPU 原生机器码不在该检查范围内。

| 产物 | 指令总数 | 命中 | SHA-256 |
| --- | ---: | ---: | --- |
| 0.5.3 主程序 Release | 3,942,471 | 348 | 50a216f91a20da1fe0cb9e849600bcc00b5a813b112269733b7afb7d30c50efb |
| 主程序 Release | 3,930,478 | 0 | 6cbef320139ffc59adc00e64c11d99833831bab7a249afc0631d96c8e3ef5129 |
| 独立整数 Release | 394,688 | 0 | 5185797b7f3e576ebc1569686814f18b77435428b772f7d64fd5e10a9ba9bb5b |
| 主程序 Debug | 6,500,746 | 0 | 93a4c675d0ee4b9b7f5a7c3ff8e893577128a69340d39d612a7daf369284b992 |
| 独立整数 Debug | 709,858 | 0 | 5acd1777983e9cba7f95fca2bd448e1a0b54d5b50873d45b59ff53b779b933e3 |
| 主程序 cargo native | 4,300,384 | 0 | 39c57d883ba4224cb8a4cf221a77db73d30945121b85dbcaeb4f78a36d1d0baa |

原主程序中 317 条 cvtss2sd 来自泛型枚举回放及错误处理。其余 31 条涉及十进制解析及二进制数值转换。修复后，整数类型字段按 JSON 语法完整扫描并校验类型，Q127.128 继续用十进制文本和宽整数舍入。此前能精确往返文本的短小数也直接使用精确词元。非法整数的错误消息可能改为 number，部分极端指数输入会由类型检查拒绝。负零、越界、错误位置和精度边界见 src/legacy_numeric.rs。

未优化 Debug 中还发现了 SSE2 常量移位的代码生成和通用有限性检查。依据 PDB 和调用位置对四个依赖单独设为一级优化。保留溢出检查、调试断言和 Direct3D 调试层。ThinLTO 关闭。最后一次修改测试辅助代码和模块顺序后，双入口增量编译 Release 11.74 秒、Debug 11.67 秒。仅为这次变更的单次记录，不用作文本改动的加速比。

## 验证与范围

- 独立整数程序按默认配置生成 133 个 LLVM 单元，原文拼接后通过 integer_audit.py。CI 单单元配置也通过。两种配置的源码与 IR 报告均为 28 项、0 命中。主程序检查最终 PE。
- 全 src 文本清单仍返回 1，29 文件 58 行，含注释、诊断字符串及类型名。number_sources.py 返回 1，四个文件共七个 DXGI_FORMAT_R16G16B16A16_FLOAT 或 DXGI_FORMAT_R32G32B32A32_FLOAT 引用，涉及 bake、precision、render、sampler 的存储接口。保留 FP16 和 FP32 纹理格式。通用依赖源码仍提供浮点 API。
- 两包定向 Clippy 及测试配置通过。主程序 34 个定向测试、独立程序 4 个定向测试通过，包括真实设备 DXIL 及 D3D11 类链接计算。保留已有 WARP 路径，本轮仅用物理设备进行 GPU 验证。全套 CI 及独立留出验收未执行。
- 整数回放 48 例，30 例完成、18 例按预期拒绝。实体 72 例，检出 6 次损坏。11 例非法相机输入未写出资产。正交 16 帧、透视 30 帧、网格和深度 30 帧通过逐像素核对，检出两张错图。
- 物理 GPU 调试层启用时，rgba.py 的 16 项正例与 13 项负例通过。包括 PNG8/16、EXR HALF/FLOAT、着色器运算和读回、分条处理、透明度、外部源和缓存失效。
- performance.py 对照旧版，10 个 MGB、19 张 PNG 逐文件 SHA-256 一致。83 次 MCP 响应仅源码指纹变化，key 11 次、resources 11 次、bake_key 7 次。d3d.rs 和 resolve.rs 参与源码指纹，现有缓存可能需要一次重建。

## 复现

[本地依赖说明及默认构建检查](../vendor/README.md)列出了四个默认 PE 的命令。以下从仓库根目录使用 PowerShell 执行。为历次运行使用不同的输出目录。对照步骤需要保留旧版的 report.json 和 rpc.json。

```powershell
$PSNativeCommandUseErrorActionPreference = $true
cargo native
python -B acceptance/integer_binary.py target/debug/mandrel.exe target/debug/native-binary.json
cargo build --locked
cargo rustc --locked --release -p mandrel-integer --bin mandrel-integer -- --emit=llvm-ir=target/release/integer-audit.ll -Ccodegen-units=1
python -B acceptance/integer_audit.py --integer-ir target/release/integer-audit.ll --output target/release/integer-audit.json
python -B acceptance/integer_binary.py target/release/mandrel-integer.exe target/release/integer-binary.json
cargo build --locked --release
$main = 'target/release/mandrel.exe'
$integer = 'target/release/mandrel-integer.exe'
python -B acceptance/integer_replay.py $integer $main tmp/check-replay 334597
python -B acceptance/fixed_solids.py $integer tmp/check-solids --seed 478130
python -B acceptance/integer_rejections.py $integer tmp/check-reject
python -B acceptance/integer_oracle.py $integer tmp/check-ortho hardware 457612
python -B acceptance/pinhole_oracle.py $integer tmp/check-pin hardware 803527
python -B acceptance/grid_oracle.py $integer tmp/check-grid hardware 803527
python -B acceptance/rgba.py target/debug/mandrel.exe tmp/check-rgba
python -B acceptance/performance.py $main tmp/check-paired --gpu --geometry --compare tmp/inc-paired/report.json
```

## 改动位置

- Cargo.toml、Cargo.lock、src/bin/Cargo.toml、.cargo/config.toml、.github/workflows/ci.yml 管理两个入口、构建参数和 CI 门禁。
- vendor/serde、vendor/serde_json 保留锁定上游库及许可，数字分派补丁见 vendor/README.md。src/legacy_numeric.rs 增加数字回放及错误边界测试。
- src/d3d.rs、src/optics_test.rs 将测试专用对象移到唯一使用处并增加硬件链接测试。src/resolve.rs、src/sample.rs、src/studio/glb.rs 调整测试模块位置。src/evaluation.rs、src/geometry_tests.rs、src/ibl_kernel.rs、src/parametric_tests.rs、src/quality_gate.rs、src/sdf/tests.rs、src/uv_address.rs 清理冗余类型转换和分块访问，保留断言。
- acceptance/incremental.py、acceptance/rgba-run.ps1 收录本地依赖。acceptance/perf-build.ps1 显式指定构建包。CHANGELOG.md、docs/INTEGER.md、acceptance/integer.md、acceptance/performance.md 和本文更新说明。
