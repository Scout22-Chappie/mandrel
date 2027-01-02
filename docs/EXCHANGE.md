# Mandrel 资产交换

## 0.7.1 交付与回读

`mandrel export scene.json -o asset.glb --preset strataweave --metadata runtime.json --dry-run` 在内存中预检完整交付集，移除 `--dry-run` 后暂存、重读并发布 GLB、`.swasset.json` 和 `.mandrel.report.json`。`convert` 和 `exchange` 也支持此预设。必需能力不足直接拒绝，`--strict` 另阻止未授权损失，`--allow-loss` 只影响后者。`topology` 表示所请求的 LOD 删除行，默认 Scene 仍为原精度几何。元数据和实测界限见 [StrataWeave 正式 v1](STRATAWEAVE.md) 与 [兼容矩阵](ASSET_COMPATIBILITY.md)。

原生标准场景导出也可独立传 `--dry-run`、`--strict`、`--allow-loss`，不适用于 `.nm.json` 和 `.mobj`。基础转存拒绝重复骨骼关节、形态目标/默认权重数不一致、非法 wrap/filter 和非标准 alphaMode。扩展转存不等于目标软件实现该渲染功能。

```powershell
mandrel export part.json -o part.glb --preset blender
mandrel convert part.glb -o edit.mgb
mandrel convert edit.mgb -o scene.gltf --preset unreal_engine
mandrel convert plate.obj -o plate.stl
mandrel exchange jobs.json
```

原生工程用 `export`。需要程序化贴图时，先用 `mandrel bake part.json --adapter hardware` 生成相同工程的贴图。检查返回的 `textures`，只有 baked 表示已带烘焙贴图。STL 和 PLY 无法承载贴图，已有烘焙的工程导出时使用 `--without-maps`。保留原始 JSON、MGB 和烘焙目录以继续参数编辑。

`convert` 接受资产文件。MCP 工具 `exchange` 的参数和 `mandrel exchange` 的文件内容相同。默认按序执行，路径相对进程工作目录，允许后一个任务读取前一个任务的输出。遇错停止，之前已发布的文件保留。每个文件单独原子写入，默认可覆盖已有同名输出。场景与纹理扩展名不区分 ASCII 大小写，保留请求的文件名。Studio 的 open、region、move、query、review 和 save 可以在同一批次编辑。save 必须在最后，输出文件和附属资源均不得已存在。项目内的 import 形状仍是几何提取，使用项目材质和可选的第一套 UV。要保留场景语义使用 Studio 或 convert。

```json
{"jobs":[
  {"input":"machine.glb","output":"machine.gltf","preset":"unity"},
  {"input":"ao.png","output":"orm.png","operations":[{"op":"pack_orm","roughness":"roughness.png","metallic":"metallic.png"}]},
  {"input":"orm.png","output":"rough.png","operations":[{"op":"channel","index":1}]},
  {"input":"normal.png","output":"normal.dds","compression":"bc5","operations":[{"op":"flip_normal_y"},{"op":"mipmaps"}]},
  {"input":"linear.exr","output":"half.exr","sample":"float16","compression":"zip"},
  {"input":"linear.exr","output":"probe.dds","sample":"float16","compression":"bc6h_signed"},
  {"input":"albedo.png","output":"color.ktx2","compression":"bc7"},
  {"input":"rgba.png","output":"rgba.basis","compression":"etc1s"},
  {"input":"rgba.png","output":"mobile.ktx2","compression":"uastc_zstd","operations":[{"op":"mipmaps"}]},
  {"input":"tiles","output":"sets.json"}
]}
```

## 0.6.2 交换策略（implemented）

以下 PowerShell 示例在一个空工作目录中运行；需将 `mandrel` 加入 PATH。预演不创建文件，实际提交使用同一组独立输入。也可以将 `batch.json` 的内容直接作为 MCP `exchange` 参数。

```powershell
@'
o panel
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
'@ | Set-Content -Encoding ascii panel.OBJ
mandrel convert panel.OBJ -o source.mgb --dry-run
mandrel convert panel.OBJ -o source.mgb --no-overwrite --verify-after-write
@'
{
  "atomic_batch": true, "strict": true, "allow_loss": ["binary32"],
  "verify_after_write": true, "overwrite": false, "resume": true,
  "max_output_bytes": 1048576,
  "jobs": [
    {"input":"source.mgb", "output":"edit.GLTF"},
    {"input":"source.mgb", "output":"view.GlB"}
  ]
}
'@ | Set-Content -Encoding ascii batch.json
mandrel exchange batch.json
mandrel exchange batch.json
```

策略位于 `jobs` 同级，不是单个作业的字段。`convert` 接受 `--dry-run`、`--strict`、`--allow-loss`、`--no-overwrite` 或 `--overwrite`、`--atomic-batch`、`--resume`、`--verify-after-write`；白名单、预算与多任务策略使用批处理 JSON。

| 参数 | 默认 | 语义 |
|---|---|---|
| `dry_run` | false | 实际读取、转换并检查依赖、损失、输出冲突、容量和预算，不发布、不创建暂存、不自动恢复。返回将写出的字节数和指纹。 |
| `strict` | false | 没有明确许可时拒绝所有列入 `loss_ids` 的损失。保守处理潜在损失，例如 OBJ 导入可能改变拓扑编号，纹理转换不保留元数据。 |
| `allow_loss` | 省略 | 布尔值显式允许全部或禁止全部，也可提供允许的 ID 数组，未列出的项禁止。优先于 strict。不能绕过错误引用、不支持的格式或编码。 |
| `overwrite` | true | false 时任何已有目标均报错，唯有 resume 确认逐字节相同的文件可复用。不得覆盖输入、符号链接、多重硬链接或目录。 |
| `atomic_batch` | false | 全批预检通过后才暂存，重读验证后提交，出错按相反顺序恢复。 |
| `continue_on_error` | false | 逐项收集失败并继续独立工作，CLI 最终仍返回非零，MCP 仍为错误。普通模式已成功的任务保留；事务模式只继续预检，任一失败均不提交。恢复或清理出错立即停止。 |
| `resume` | false | 恢复同一输出集合的未完成事务，再按当前输入重算，逐字节相同的已有目标免写。不是单凭路径、时间戳或指纹跳过。 |
| `verify_after_write` | false | 暂存时重新解析文件，提交后再逐字节比对所有主文件和附属文件。失败回滚。 |
| `max_output_bytes` | 不限 | 正整数，限制全批编码总字节数，含附属文件和复用文件；不等于内存上限。 |

先用默认损失策略预演，读取 `results[].loss_ids` 后制定白名单。ID：`source_layout`、`hierarchy`、`attributes`、`materials`、`animations`、`skins`、`cameras`、`morph_targets`、`metadata`、`linear_maps`、`binary32`、`channels`、`mipmaps`、`origin`、`compression`、`color_transfer`、`sample`。`strict` 针对转换器报告的损失类别，不承诺保留源文件布局或十进制输入的无限精度。

**报告。** `status` 为 `planned`、`written`、`skipped` 或 `failed`。`inputs` 含实际读取的外部资源；`files` 列出主文件和附属文件的 `path`、`bytes`、`fingerprint`（FNV-1a 64 位十六进制，非密码学签名）。`resources` 只列附属路径，`total_bytes` 含全部，`conversion_ms` 为转换和预检耗时，`elapsed_ms` 为批次总耗时。UDIM 逐瓦片信息在 `tiles`。场景另列 `counts`、`attributes`、`losses`、`precision`、`node_changes`、`material_changes`、`units` 和 `coordinate_system`；计数与保留清单以规范化后的源场景为基准。动画输出分量最大误差是不同通道的数值上界，不是姿态或画面误差。`verification` 为 `not_written`、`not_requested`、`byte_identical` 或 `verified`。`transaction.staged` 和 `transaction.final_readback` 区分暂存验证和最终路径复读。验证使用本程序的解码器与字节比对，不是第三方兼容性认证。错误见 `error.details.results`、`rollback_status`、`cause`；`exchange_loss` 包含 `blocked_loss_ids`。

**事务与恢复。** 预演和整批事务要求任务彼此独立；可共享输入，不允许任务链直接读取批内输出。要做流水线请采用普通顺序模式或拆为多个批次。按实际生成的 bin、MTL、图片、预设清单和 UDIM 展开路径检测重名，保护外部缓冲、独立图片、MTL 及 ORM 输入；CLI 同时保护批处理文件。顺序模式不提前推测后续任务的资源。目标父目录必须已存在。按 Windows 驱动器或共享根估算暂存空间，未预留配额、日志或文件系统元数据空间；预演不探测写权限或锁。完整原子批次需在内存中保留各作业的编码结果；大型任务按资源预算分批。严格、预演、整批或写后验证还会解码场景内嵌图片，受下述编解码子集及尺寸限制。

整批事务在每个输出目录内使用独立的 `.mandrel-exchange-<id>.stage`，`new` 保存原文件名以便重新解析相对引用，`old` 保存被替换的文件。第一项输出所在目录内的 `.mandrel-exchange-<id>.journal` 同步记录清单和阶段；每个文件只在所属磁盘移动。未开启整批事务时，显式写后验证、禁用覆盖或续传也按单个作业使用此流程。所有文件验证通过后才清理备份。若进程中断，保持原输入内容、转换选项、作业顺序、输出名与附属文件集合不变，加入 `resume:true` 重跑；准备中丢弃暂存，提交中恢复旧文件，已提交只完成清理。若日志损坏、备份缺失、输出被外部改写或目录不可用，停止并保留恢复材料，先备份现场，再按错误中给出的路径人工排查。不要删除尚未恢复的 `old` 或在同一目录并发发布相交的文件集。

**保证范围（partial）。** 这是带回滚的多文件发布，不提供同时可见的文件系统快照。跨目录和跨磁盘仍逐文件提交；提交期间读者可见中间状态，进程中断到恢复完成之间亦然。不能保证断电时的文件系统元数据持久性、网络共享故障下的恢复、外部并发写入隔离或在原输入丢失时自动重建输出。断电、跨盘故障注入及第三方宿主兼容性为 `not_verified`。

## 场景支持矩阵

| 格式 | 读取 | 写入 | 边界 |
|---|---|---|---|
| MGB | 是 | 是 | 原生 Q127.128，保留线性主贴图契约 |
| GLB 2.0 | 是 | 是 | JSON 及单个 BIN，其他 chunk 拒绝 |
| glTF 2.0 | 是 | 是 | 输入可用多缓冲、相对 URI、base64、独立图片。输出同名 bin，图片也在 bin 中 |
| OBJ / MTL | 是 | 是 | v、vt、vn、RGB(A) 顶点色、独立及负索引、多边形、对象分组、usemtl。Kd、d/Tr、Ke、Pm、Pr、map_Kd、map_Ke、norm、map_Ka、map_Pr、map_Pm，PNG/JPEG。其余指令报错。法线贴图用 norm |
| MOBJ / MMTL | 版本 1 | 原生工程 | 原生导出保留 MMTL 2 线性能力。交换读取不支持 MMTL 2 |
| STL | ASCII 单实体、二进制 | 二进制 | 无单位，按米解释。无材质和 UV，重算法线，不支持属性字 |
| PLY | ASCII、小端二进制 | ASCII | 顶点位置、法线、u/v、颜色和面索引。合并对象，不支持其他元素 |
| FBX、USD、Alembic、3MF | 否 | 否 | 后续工作，未知扩展名直接报错 |

GLB、glTF 和 MGB 之间按访问器重排，保留场景、节点、共享网格、TRS/矩阵、蒙皮、逆绑定、动画、Morph、UV、颜色、切线、材质、相机和已识别的扩展数据。支持密集、交错和稀疏输入，稀疏展开为密集。资源必须在源文件目录树内。压缩网格、任意第三方扩展、带列填充的小型整数矩阵不在支持范围。未知或未声明的扩展载荷拒绝转换；`EXT_mesh_gpu_instancing` 可以随场景保留，但无法直接展平到静态格式。Studio 的几何操作要求可逆变换和未压缩三角形、连续位置。编辑范围与可转存范围不同。静态格式导出遍历全部网格节点，在基础姿态应用世界矩阵和镜像绕序，无法保留层级、动画、蒙皮、Morph、额外 UV 和切线。详见结果 losses。源文件布局、注释、孤立未引用字节和数字拼写不保真。

几何文件的 IEEE 754 转换使用整数位运算。binary32 写入按最近值、偶数优先舍入。precision 给出访问器分量总数、发生舍入的数量、最大绝对误差、以 2^128 为分母的分子及最坏位置。另列局部 POSITION 的最大误差（米）和动画时间最大误差（秒）。STL 对应部件及其分量。负零归零，非有限值和无法精确映射到 Q 的二进制输入拒绝。十进制文本按 Q 解析，不计入二进制误差。MGB 线性主图转标准 glTF 时转换到 UNORM16 PNG，色彩图执行 sRGB 编码，超范围报错，保留 MGB 作为 HDR 主档。

## 纹理支持矩阵

| 格式 | 读写子集 |
|---|---|
| PNG | 灰度、RGB、RGBA，8/16 位。读取展开低位灰度、调色板、透明色与灰度 Alpha |
| JPEG | RGB8，另可写灰度，质量 95，有损 |
| WebP | 单帧 RGB(A)8，写入无损 |
| BMP / TGA | BMP 支持 RGB、RGBA 和调色板输入；TGA 支持 R8、RGB(A)8、RLE、四种原点及索引输入 |
| TIFF | 单页 R/RGB/直通 RGBA，UNORM8/16、HALF、binary32。读取大小端、分条、平面、PackBits、LZW、Deflate。输出小端无压缩交错条带 |
| EXR | 单部件有序扫描线，HALF 或 binary32，默认无压缩，可选 rle、zips、zip |
| Radiance HDR | RGBE，支持不同扫描方向和新旧 RLE，输出有损 |
| DDS | DX10 单张 2D，R/RGBA 8/16 位 UNORM、HALF、binary32；BC1–7。另读旧式 DXT1/3/5、ATI1/2、BC4U/5U |
| KTX2 | 单张 2D，原始格式和 BC 同 DDS，另支持 zlib、zstd、Basis Universal ETC1S/BasisLZ、UASTC LDR 4×4（可加 Zstandard） |
| .basis | 单张 2D，可带多级，UASTC LDR 4×4 或 ETC1S，内置码本；不接收视频、数组、外置码本或 HDR |

`sample` 取 unorm8、unorm16、float16、float32。仅显式转换精度，计算使用 Q31.32。不自动色调映射。mipmaps 生成完整盒式过滤链，直接处理传入数值，颜色先用 srgb_to_linear 转换，反向用 linear_to_srgb。两项要求 UNORM RGB(A)。法线翻转只改变绿色。通用图像作业不保留原始 ICC、EXIF 或元数据。DDS/KTX2 原始 RGB 扩为不透明 RGBA。多级输入不能直接保存为单级格式。

- `compression`：bc1 不透明 RGB、bc2/bc3/bc7 RGB(A)、bc4 单通道、bc5 RGB 仅存 RG，解码 B 为零。以上要求 unorm8。bc6h 为非负 HDR，bc6h_signed 可含负值，两者要求不透明 float16 RGB，结果为三通道。编码用 BC6H 模式 11–14、BC7 模式 4–6，解码覆盖全部合法模式。
- `etc1s`、`uastc`（或 `basis`）要求 unorm8 RGB(A)，可写 .basis 和 .ktx2，.basis 默认 uastc。`uastc_zstd`、`zstd` 和 `zlib` 只写 KTX2，后两者无损压缩原始像素。块量化有损，`max_error_q32` 仅统计 sample 转换，不代表块压缩误差。KTX2 默认线性标记，执行 linear_to_srgb 后写 sRGB 标记。导入 glTF 的 KHR_texture_basisu 时保留扩展载荷，预设和 MTL 取最高分辨率解码为 PNG。

输入输出文件名同时包含 <UDIM> 时按瓦片编号升序批量转换，pack_orm 的配套路径可使用相同标记。目录输入识别如 panel_base_color.1001.png、panel_normal.1001.png、panel_ao.1001.png、panel_roughness.1001.png、panel_metallic.1001.png 的同组 UDIM，按组和瓦片输出清单，三张标量图齐全时生成 ORM。未匹配项见 skipped。不会改变 UV 或自动拼成图集。颜色语义按命名指定，源文件的色彩管理仍需核对。

## 材质预设

`blender`、`maya`、`3ds_max`、`substance_painter`、`three_js` 产生独立金属度、粗糙度和 AO。`unity` 输出 HDRP Mask Map，RGBA 对应金属度、AO、全一细节遮罩、光滑度。`unreal_engine` 和 `godot` 输出 ORM。3ds Max、Substance Painter 和 Unreal 的独立法线采用负 Y。清单含着色器、单位换算、原始材质参数和通道文件。glTF 本体保持标准约定。预设面向材质重建，未在八款软件内逐一实测，不含宿主插件或自动接线。线性主档先转标准 GLB 再使用预设。

## 定向验证

新增无 GPU、无外部模型的公开 CLI 测试：

```powershell
cargo test --locked --release -p mandrel --test universal_exchange
```

```powershell
cargo test --locked --release -p mandrel --bin mandrel studio::glb::exchange:: -- --test-threads=1
cargo build --locked --release -p mandrel --bin mandrel
python -B acceptance/integer_binary.py target/release/mandrel.exe target/release/exchange-audit.json
python -B acceptance/exchange.py
```

最后一项要求本地 Meridian 原始 MGB、历史 GLB 和物理 GPU。将输出目录中的 meridian.glb 传给 acceptance/meridian_validate.cjs 执行 Khronos 校验。脚本还运行硬件专用验收：从各文件的网格、骨架、材质和内嵌图片独立构建渲染输入，比较绑定与 1 秒动作的正面及材质分格读回，输出 `pbr.json`。此入口限定 Meridian 的两套 RGB8 图集契约，不是任意 glTF 查看器。

```powershell
npm install --prefix tmp/exchange-tools --ignore-scripts --no-audit --no-fund three@0.188.0 @napi-rs/canvas@1.2.1 pngjs@7 gltf-validator@2.0.0-dev.3.10 basisu@1.16.3
$env:NODE_PATH=(Resolve-Path tmp/exchange-tools/node_modules).Path
# BLENDER 和 GODOT 指向本机可执行文件；未指定时只做文件校验和 Three.js 导入。
node acceptance/presets.cjs <由 examples/surface/groove.json 烘焙导出的 plate.glb>
# 另需 tmp/exchange-tools/ktx/bin 下的 KTX Software 4.4.2 和 tmp/exchange-tools/texconv.exe
python -B acceptance/texture_codecs.py
```

`presets.cjs` 对八份 GLB 执行 Khronos 校验，并独立解码 2048² 贴图逐通道对照。`host: null` 表示没有在该宿主内实测。导入探针测试 GLB 与独立贴图的加载和材质绑定，不代表宿主渲染像素一致。

## 依赖

Zstandard 使用 ruzstd 0.9.1 和 twox-hash 2.1.5（MIT），Deflate 使用 flate2（MIT 或 Apache-2.0）。

image-webp 0.2.5 采用 MIT 或 Apache-2.0。jpeg-encoder 0.7.1 采用 MIT 或 Apache-2.0 并适用 IJG 条款。This software is based in part on the work of the Independent JPEG Group. 许可证见 vendor/exchange-licenses。


## 0.6.2 本地实测记录

[验收报告](../acceptance/universal/results.md)列出交换事务负例、外部纹理解码、八种材质预设、三个宿主导入、Meridian 重导出精度和物理显卡 PBR 对照。[测量数据](../acceptance/universal/results.json)含 GLB 哈希及对照结果。其余宿主和断电恢复未验证。

## 0.6.1 本地实测记录

- Release 定向测试 42 项通过。KTX Software 4.4.2 校验 13 份带 mip 的 KTX2；Basis Universal 校验两种 .basis 输出。256² 测试图上，DirectXTex 对两种 BC6H 的 HALF 解码字和 BC7 的 RGBA8 结果与 Mandrel 一致。Mandrel 编码的 UASTC、UASTC+Zstd、ETC1S 与 `ktx transcode --target rgba8` 解码结果一致；反向读取 toktx 编码的 UASTC、UASTC+Zstd 各有 20,304 / 262,144 个通道值差 1 级，ETC1S 无差异。此项是解码器间对照，不是有损编码前后相同。
- Meridian 物理 GPU 为 NVIDIA GeForce GTX 1050 Ti。17 种材质、两套图集、6 张 4096² 贴图，548 个访问器和图片逐项匹配历史 GLB；再次导出 GLB 字节相同，Khronos Validator 零错误零警告。导入后绑定及动作姿态的正面和材质分格共四组 PBR 回读均与历史 GLB 逐像素一致。与未舍入 MGB 比，绑定和动作正面分别变化 21 和 24 像素（最大通道差 22 和 1 级），材质分格分别变化 29 和 30 像素（最大差 2 和 1 级）。
- 刻槽板八种预设的 GLB 校验、贴图通道、法线方向、单位和绑定清单通过。Blender 5.3.1、Godot 4.8 与 Three.js r188 的加载和材质绑定实测通过。未找到 Maya、3ds Max、Substance Painter、Unity、Unreal Editor；这五项只有文件证据，不能推断宿主兼容。
- Windows x64 Release 主程序 PE 4,746,563 条、独立整数程序单代码生成单元 PE 380,458 条指令，`integer_binary.py` 均为零命中。`integer_audit.py` 对独立程序源码与 LLVM IR 共 28 项零命中。不覆盖动态库、驱动、GPU 机器码及第三方验收程序。

## 0.6.0 本地实测记录

2027-01-01，Windows x64 Release，NVIDIA GeForce GTX 1050 Ti，Direct3D 11 物理适配器。11 项定向测试通过。本次未运行整仓回归。最终主程序的 PE 反汇编检查了 4,404,961 条指令，浮点算术及转换命中 0，不覆盖系统 DLL 和驱动。可执行文件 SHA-256 为 `07bedc04780a2c97d353ab1c663d3b4c05bf0be6e5a1e0f2820229d28a123e27`。

- Meridian 共 71 个网格、133 个节点、17 个材质、62 个关节、49 个动画通道。主档逆绑定误差 0，449,028 组权重之和均为 65535。回读文件通过独立 MGB 极值、索引、权重和动画布局检查。场景、材质、节点、骨架、动画及网格描述与输入 MGB 相同。548 个逻辑访问器和 6 张 4096² 图片逐项匹配历史 GLB。GLB 重新导入再导出完全相同，SHA-256 为 `b1939edb46800c6c3d85041de55f3de81d500c13a7ed145bb9bf1f5078feeaa9`。Khronos Validator 2.0.0-dev.3.10 报告 0 错误、0 警告、0 信息、0 提示。
- 写入 binary32 的 5,398,883 个分量中，4,933,753 个发生舍入。局部顶点坐标分量最大误差约 59.605 nm，时间最大误差约 79.473 ns。256² 正面视图分别比较绑定姿态与动画第 1 秒。两次硬件四通道诊断图均与历史 GLB 字节一致。与原始 Q 主档对比，轮廓、深度、部件 ID 无变化，灰模分别有 9 和 4 个像素变化，最大通道差为 1 和 2 级。此次没有对导入的 Meridian 做全材质 PBR 像素级复现。
- 曲面刻槽板使用 examples/surface/groove.json，硬件烘焙 2048²、生成 Unity 贴图和 GLB，原生正视 PBR 渲染前景 66,398 像素。Khronos 零错误零警告。通过 MCP exchange 往返 GLB、外部 bin 的 glTF 和 GLB，字节相同。另试旧夹爪工程，Router.front 的 mill 在原生截面校验时被拒绝，未进入导出阶段。
- 纹理测试涵盖小图逐像素往返、JPEG 解码尺寸、DDS BC1–5 与 KTX2 多级布局、RGBE、HALF 和 binary32、4096×1024 灰度 16 位、UDIM、ORM、法线翻转及 HDRP 遮罩。未用第三方客户端验证每种编码变体。
