# Meridian 07 角色交付与增量复验

工程源文件为 [meridian.json](../examples/meridian/meridian.json)，视图清单为 [views.json](../examples/meridian/views.json)。使用原生 humanoid 和程序化材质。没有导入外部模型、照片、图案或 HDR。工程指定程序化灯棚 24°。已生成的本地模型和证据位于 models/meridian，入口为 index.html。

## 实测范围

Mandrel 0.5.7 Release，NVIDIA GeForce GTX 1050 Ti，4 GiB，物理适配器。两套 4096² RGB8 贴图组。角色几何门、真实覆盖回读及重新加载贴图的检测均调用现有 quality_gate。主程序导出 MGB。独立脚本只转换当前角色的定点数据流和头字段，保留贴图、索引、动画和蒙皮。Khronos glTF Validator 2.0.0-dev.3.10 的 GLB 结果为 0 错误、0 警告、0 信息、0 提示。

| 指标 | A-Pose | 动作中点 |
|---|---:|---:|
| 三角面 | 784608 | 784608 |
| 共享顶点 | 392928 | 392928 |
| 总面积 m² | 7.818904 | 7.844279 |
| 总有向体积 m³ | 0.07015472 | 0.07061758 |
| 穿插 / 检查组 | 0 / 2404 | 0 / 2404 |
| 最小三角面积比 | 1 | 0.587564 |
| 最小部件体积比 | 1 | 0.977753 |

两种姿态均为流形且封闭。62 个关节，49 条动画通道，逆绑定最大误差 0，449028 组导出权重均合计 65535。最低点分别为 +0.017 和 −2.363 mm。背面肩带局部遮住编号。GPU 与重新载入的独立覆盖计数分别为 main 5357220 / 5357216、portrait 6599029 / 6599024。原始指标见 check.json。

最初的肩带和胸袋穿插已通过移动胸袋和收窄肩带消除。首轮完整硬件运行在写入质量报告、MGB 及 21 张图后遇到 0x887A0006。对屏幕整块分批后，按原工程及烘焙指纹复验全部 24 个视图，已有 21 张结果逐字节一致。证据见 evidence/char.txt、evidence/replay.txt 和 renders.json。没有重复执行未改变的烘焙。

## 通用交换复验

0.6.0 起 meridian_glb.py 仅保留角色专属审计，调用 mandrel convert 输出 GLB。使用 acceptance/exchange.py 在独立目录对照原始成品的全部逻辑访问器、嵌入贴图、二次导出及硬件诊断图。先保留 0.5.7 的 GLB 对照文件。

## 定向命令

以下是从仓库根目录执行的复验命令。完整角色硬件测试会重新烘焙，只有需要新烘焙证据时才运行。

~~~powershell
cargo test --release -p mandrel --features hardware-tests --bin mandrel --test surface_textures --test preview_fps --no-run
cargo test --release -p mandrel --features hardware-tests --bin mandrel -- geodesic:: preview_fps_contract dense_tile_batches --nocapture --test-threads=1
cargo test --release -p mandrel --features hardware-tests --test preview_fps -- --nocapture --test-threads=1
cargo test --release -p mandrel --features hardware-tests --test surface_textures -- hardware_fragmented_faint_print hardware_rotated_print_scale hardware_rotated_lattice hardware_right_angle_distance native_examples_and_invalid_segments projected_paths_and_geometry_identity --nocapture --test-threads=1
python acceptance/surface_budget.py
cargo test --release -p mandrel --features hardware-tests --bin mandrel meridian_delivery -- --nocapture --test-threads=1
python acceptance/meridian_glb.py models/meridian/meridian.mgb
npm install --prefix tmp/meridian-tools --ignore-scripts --no-fund --no-audit gltf-validator@2.0.0-dev.3.10
$env:NODE_PATH=(Resolve-Path tmp/meridian-tools/node_modules).Path
node acceptance/meridian_validate.cjs models/meridian/meridian.glb
python acceptance/meridian_replay.py
~~~

只重绘时执行最后一行。可用 target/release/mandrel.exe preview models/meridian/meridian.json --adapter hardware --fps 120 查看角色。预览限制 1–240 FPS，默认 60，等待消息时不持续渲染。离屏和烘焙命令不接受帧率参数。

## 曲面和印花

- 跨面实测采用 65024 个三角面、4096 个源线段和 1870137 条记录。窗口表 239637632 字节，原布局同数量估算 965833216 字节。GTX 1050 Ti 实际烘焙 34668 个覆盖纹素，金属度范围 0–255。可查 evidence/surface/measurements.json 和 belt.png。没有对任意输入承诺固定的耗时或空间上界。
- 可见像素 3136 / 24000，RGB 端点为 [124,136,138] 与 [125,136,138]。完整可见间隔为 30 个，角度 90°、宽 8 px、节距 24 px。双条负例未报告节距。可查 evidence/faint/review.json 与 evidence/pair/review.json。此结果针对锁定相机下的双色印花，不代表完全遮挡、任意光照或噪声条件下都能识别。
- 帧率边界和负例通过。设为 5 FPS 并连续触发通道切换，实测最短间隔 218744300 ns。默认 60 和显式 240 的单帧窗口均在硬件上验证。详见 evidence/fps.txt。
