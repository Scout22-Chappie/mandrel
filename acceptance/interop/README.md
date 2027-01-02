# Mandrel 与 StrataWeave 的私有联调

在有授权的 Windows x64 开发者终端中，从 Mandrel 仓库根目录执行。普通 Mandrel 构建和公开 CI 不需要 StrataWeave。下列流程会读取私有引擎、编译 SDK 消费程序、保存原始工具输出。**构建和验收目录留在本机 `target/`，不要提交或上传到公开 CI。** 对外分享结果前应剔除私有清单、路径、日志、源码、二进制及其他构建产物。

## 准备

- 已构建的 `target/release/mandrel.exe`，已授权的 StrataWeave Git 检出或同一版本的已安装 SDK 与 `sw-asset.exe`。必须包含 Importers 组件。
- x64 C++23 编译器、CMake 3.25+、Ninja，以及与引擎匹配的 GLM、json-c、PNG 1.6+、ZLIB；启用了 JPEG 的 SDK 还需要 JPEG。动态库目录需在 `PATH` 中。
- Python 3.10+，支持 Draft 2020-12 的 `jsonschema`；全新生成五组资产还需 Node.js 和游戏验收使用的 Khronos glTF Validator。
- `--hardware` 需要 Mandrel 的物理 GPU 测试环境。它要求 Mandrel 的 D3D11 两级场景回读证据，并不把 `sw-asset` 的 CPU 预览记作引擎 GPU 验证。

```powershell
python -m pip install 'jsonschema>=4.18,<5'
npm install --prefix tmp/exchange-tools --ignore-scripts --no-audit --no-fund gltf-validator@2.0.0-dev.3.10
$E = (Resolve-Path '../StrataWeave-Engine').Path
$Deps = "$E/build/deps"
```

## 构建 CLI 和采样程序

建议从同一引擎检出构建，确保能把实际 SDK 版本、提交和工具输出关联起来。下例使用已有的静态依赖安装前缀。若使用 vcpkg 等依赖管理器，按引擎的构建说明改用相应工具链，移除示例中的特定库路径。

```powershell
$Libraries = @(
  "-DPNG_LIBRARY_RELEASE=$Deps/lib/libpng16_static.lib",
  "-DZLIB_LIBRARY_RELEASE=$Deps/lib/zlibstatic.lib"
)
cmake -S acceptance/interop -B target/interop-probe -G Ninja -DCMAKE_BUILD_TYPE=Release `
  "-DSW_SOURCE:PATH=$E" "-DCMAKE_PREFIX_PATH=$Deps" @Libraries
cmake --build target/interop-probe
```

此模式会在 `target/interop-probe/` 中构建 `sw-asset.exe` 和 `sw-probe.exe`。后者是独立的只读 C++ 消费程序，通过 SDK 的公开接口读取 CLI 不输出的关节、动画、材质、实例和变形顶点，不是替代引擎的模拟程序。

也可从已安装且移动过的 SDK 构建消费程序，**使用不同的构建目录**：

```powershell
$SDK = "$E/build/relocated sdk"
cmake -S acceptance/interop -B target/installed-probe -G Ninja -DCMAKE_BUILD_TYPE=Release `
  "-DCMAKE_PREFIX_PATH=$SDK;$Deps" @Libraries
cmake --build target/installed-probe
```

此时下文改用 `--sw-asset "$SDK/bin/sw-asset.exe" --probe target/installed-probe/sw-probe.exe`。若没有对应的 Git 检出，用 `--engine-sha` 指定有来源记录的完整 40 位提交，代替 `--engine-root`，并把清单和 Schema 路径指向实际安装位置。脚本要求 SDK 报告的提交和目标提交一致、SDK 与 CLI 的实时能力相同。静态清单中的 `JPEG: build_optional` 按二进制实际解码支持核对。若现有安装与检出不一致，应重建，不要把旧安装的结果归到新提交。

## 执行

每次指定一个**不存在**的输出目录。`--cases` 可只选部分，省略时使用 A 机械、B 汽车、C 人形、D 多房间建筑、E 四足动物全部五项。以下各步骤应检查进程退出码，非零即验收失败。

```powershell
$Common = @(
  '--mandrel', 'target/release/mandrel.exe',
  '--sw-asset', 'target/interop-probe/sw-asset.exe',
  '--engine-root', $E,
  '--capabilities', "$E/strataweave.capabilities.json",
  '--schema', "$E/schemas/strataweave.asset.v1.schema.json"
)
python -B acceptance/interop/validate_strataweave.py @Common --out target/interop-071 --cases A B C D E --hardware
```

默认调用 [游戏资产验收](../game/validate.py) 在输出目录的 `game/` 下执行原生生成、局部编辑、MGB 保存与重开、自动交付、Khronos 校验和采样。若无物理 GPU，省略 `--hardware`，该次生成的 Mandrel 硬件状态为 `not_verified`。不得改用软件设备。

若已用相同 Mandrel 可执行文件完成游戏验收，使用 `--reuse` 指向含 `results.json` 和各案例目录的游戏输出根目录。脚本核对二进制和资产指纹，复制三件交付文件到新目录，再执行真实引擎联调；不改写原输出，也不重复执行游戏生产步骤或 GPU 回读。此模式的 `--hardware` 要求已有合格硬件证据。

```powershell
python -B acceptance/interop/validate_strataweave.py @Common --reuse target/interop-071/game `
  --out target/interop-recheck --cases B C --hardware
```

## 证据与判读

- `results.json` 记录工具版本、提交、工作区状态、可执行文件、Schema、清单和资产 SHA-256、案例状态、实测值与最大误差。`commands.jsonl` 记录工作目录、完整参数、退出码及 `logs/` 中原始 stdout/stderr 的位置；生产命令在游戏案例的 `commands.jsonl`。失败时保留已生成的证据，不以部分通过代替完整验收。
- 每组分别检查独立 `asset.glb` 和 `asset.swasset.json`。引擎报告显式写入 `asset.strataweave.report.json`，不覆盖 `asset.mandrel.report.json`。`inspect` 检查默认距离、20 米以及切换点和紧邻的两个 binary32 距离。`benchmark` 测量 CPU 加载与实例化；`preview.png` 是 CPU 帧，`object-id.png`、`lod-id.png` 检查可见节点归属。
- `production-samples.json` 是从实际 GLB 流独立求得的参考值。`logs/sdk-samples.stdout` 为 SDK 原始 JSON。对照静止状态及每段动画的 0、0.0625、0.5、1、2 秒，逐级比较世界矩阵、材质绑定、蒙皮、Morph、顶点、插座与碰撞体，并直接核对 Mandrel Studio 的 MGB 和 GLB 采样点。刚体包围盒按局部 AABB 变换后的八角点求界；蒙皮与形变网格按实际变形顶点求界。世界碰撞盒另与生产报告的两端极值比较，不表示已创建物理刚体。
- 索引、计数、时间、逆绑定与预算精确比较。浮点边界以 binary32 单位舍入误差 `u = 2^-24` 为基础，逐分量使用 `倍数 × u × max(1, |参考值|)`；世界矩阵 96 倍、顶点与包围盒 128 倍，覆盖层级复合、四元数插值及四影响蒙皮。各字段倍数、单位和实测误差见 `results.json` 的 `tolerances` 和案例 `errors`。资源字节按引擎解码口径，不能用 Mandrel 的 GPU 估算替代。
- `negative/` 在首个通过案例的独立 GLB 副本旁生成 11 份新输入，分别核对 Schema 结论、引擎退出码和诊断。语法合法不等于运行时合法。
- `schema_valid`、`capability_compatible`、`engine_import_verified`、`runtime_verified` 和 `gpu_render_verified` 分开记录。只有真实 SDK 采样对照成功才记运行时通过。本流程不调用 StrataWeave 的图形后端，因此其 GPU 渲染始终为 `not_verified`。
