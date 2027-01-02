# Mandrel 的 JSON 数字通道

主程序直接使用两个本地依赖 mandrel-serde 和 mandrel-json，保留库名 serde 和 serde_json。独立整数程序在 src/bin 中单独声明依赖，沿用 crates.io 原包和自身的整数解析器。两个可执行文件共享根清单的工作区版本。主程序的本地补丁保留 crates.io 的库源码、构建脚本、作者和 MIT 或 Apache-2.0 许可。各目录包含两份许可证。serde_json 的 lexical 模块保留 Alexander Huszagh 的署名。未复制上游测试及开发依赖。

| 上游包 | crates.io 原包 SHA-256 |
| --- | --- |
| [serde 1.0.230](https://github.com/serde-rs/serde/tree/0233d417233589e5429d6235cacdb93d738d543a/serde) | 8437a8b4601ee770ce0c773480d21c760ee62f8fd64acfa662c4ab70a984f7a9 |
| [serde_json 1.0.157](https://github.com/serde-rs/json/tree/fb0e0849a5f39efdf2847519d762fd130ec9f290) | debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc |

## 本地改动

- `serde/src/private/de.rs` 在自描述的 Content 回放和错误报告中消除隐式扩位。Mandrel 的 JSON 输入只产生整数和 arbitrary_precision 数字词元。若其他格式向这条通道传入二进制浮点，直接拒绝。
- `serde_json/src/number.rs` 保持原有整数分派顺序和负零规则。其余数字直接走原有的精确词元通道，跳过转成双精度再格式化比对的步骤。之前只有格式化后文本完全相同的数字才会经该分支传给 Number 和 Value，两条路径最终得到的十进制文本相同。
- `serde_json/src/de.rs` 和 `src/value/de.rs` 对有类型的 8 到 64 位整数及数字键使用原有的 arbitrary_precision 扫描器。越界、小数、指数和负零不会转成二进制浮点来报告类型错误。错误文本可能从近似值改为 number。保留 128 位专用读取器。
- 补丁仅供本项目的 JSON 配置使用。上游通用库仍有显式浮点 API，若后续引入调用，必须重新验证产物。升级时先核验新包及许可，复核上述四个文件和数字词元协议，同时更新锁文件和版本约束。

## 复验

```powershell
cargo build --locked
python -B acceptance/integer_binary.py target/debug/mandrel.exe target/debug/main-binary.json
python -B acceptance/integer_binary.py target/debug/mandrel-integer.exe target/debug/integer-binary.json
cargo build --locked --release
python -B acceptance/integer_binary.py target/release/mandrel.exe target/release/main-binary.json
python -B acceptance/integer_binary.py target/release/mandrel-integer.exe target/release/default-integer-binary.json
cargo test --locked --bin mandrel -- legacy_numeric::tests storage::tests studio::numeric::tests script::numeric_tests exact_integers_and_decimal_boundaries --test-threads=1
```

Debug 保留断言、溢出检查和 Direct3D 调试层。simd-adler32、zmij、serde_core 和 mandrel-json 单独使用一级优化，避免 LLVM 在未优化的 x64 整数移位及有限性检测中生成转换和比较指令。ThinLTO 保持关闭。

PE 检查包含静态链接代码。位复制、重排、掩码、外部 DLL 和设备驱动不在该算术指令检查范围内。检查动态编译的 HLSL 需使用引擎的 DXBC 和 DXIL 审计。
