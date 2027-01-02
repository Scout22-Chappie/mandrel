# Mandrel 线性纹理与成片

将以下工程保存为 plate.json。旧工程省略 bake.precision 时沿用原有 sRGB PNG 与数据 PNG，bit_depth 只接受 8 或 16，默认 16。迁移时删除 bit_depth。两种声明同时出现会报错。

```json
{
  "studio_yaw_deg": 32,
  "materials": [{
    "id": "panel", "color": [48,60,70], "roughness": 0.375,
    "graph": {
      "nodes": {
        "paint": {"op":"linear_color","value":[0.25,0.5,0.75],"space":"linear_srgb"},
        "lamp": {"op":"linear_color","value":[1,1.00000011920928955078125,16],"space":"linear_srgb"},
        "h": {"op":"scalar","value":-0.125}
      },
      "outputs":{"base_color":"paint","emissive":"lamp","height_mm":"h"}
    }
  }],
  "parts":[{"part_id":"plate","material":"panel","shape":{"type":"box","size":[1,1,1]}}],
  "bake":{"resolution":256,"seed":131,"ao_samples":1,"ao_radius":0.1,"edge_width":0.01,
          "precision":{"mode":"float32","evidence":true,"gpu_bytes":4000000}}
}
```

```powershell
mandrel bake plate.json --adapter hardware
mandrel export plate.json -o plate.mgb
mandrel export plate.json -o portable.mobj
mandrel render plate.json --maps-from plate.mgb --view front --size 256 --adapter hardware -o light.exr
mandrel render plate.json --pass base_color --view front --sample unorm16 --adapter hardware -o paint.png
mandrel render plate.json --view front --adapter hardware -o preview.png
Get-Content -Raw plate.maps/manifest.json | ConvertFrom-Json | Select-Object -ExpandProperty maps
```

自动方案把 precision 换成 `{"mode":"auto","purpose":"production","overrides":{"height_mm":"float32"}}`。可指定 unorm8、unorm16、float16、float32。记录逐图全量扫描的候选、最大分量误差与坐标，误差单位为 2⁻³²，比较对象是烘焙读回数据。默认上限见 [冻结约定](rgba-contract.md)。max_error 可显式指定绝对上限。允许显式格式超出默认误差可设 allow_lossy_master，越界仍拒绝。共同打包的通道若要求不同的强制格式则报错。自动决策只改变落盘精度。内部采样仍使用 128 位纹素。gpu_bytes 约束烘焙纹理暂存，包含 UV 地址、条带输出、覆盖、传输和读回，未计驱动、编译器、几何、CPU 副本和渲染常驻集。单张 4096 平方的 RGBA32F 顶层为 256 MiB。evidence 额外保存扩边前的原始读回，按行小端四通道，coverage 为单个整数。只在有覆盖的区域解析原始样本。

purpose 设为 preview 时图集放在独立的 .preview.maps 目录。普通线性烘焙仅在整个工程修订、采样配置、内核和实际适配器相符时复用，并检查贴图和覆盖图指纹。evidence 为 true 时强制新鲜回读。正式贴图采用内容指纹文件名，最后替换 manifest.json。中断可能留下未引用的文件。

普通 render 仍输出显示 PNG。指定 --sample 选择线性母版，默认 RGBA，可加 --rgb。EXR 默认 float32。线性 PNG 拒绝超出 [0,1]，因此示例场景执行 `mandrel render plate.json --sample unorm16 -o hdr.png --adapter hardware` 应失败。语义 ID 只使用原有整数通道。主渲染通过 --maps-from 重新打开 MGB 内嵌图集，几何、材质和布局仍由同一原生工程提供。MGB 纹理契约 1 记录布局、语义、样本、文件指纹及设备，MOBJ 使用同级 MMTL 和 .maps 目录。旧版 MGB 阅读器会拒绝新的资产格式。无贴图导出不需要运行 check。

## 文件与数值域

EXR 支持无压缩单段扫描线、全采样、统一 HALF 或 FLOAT，通道为 R、RGB 或 RGBA。支持窗口偏移、按偏移表寻址和通道乱序。颜色为线性 sRGB D65，Alpha 直通。数据图不使用传递函数。graph.image 按文件内容识别线性 RGB(A) EXR，缺少 Alpha 时使用 1，旧 PNG/JPEG 默认按 sRGB 解码。带线性 gamma 标记的 PNG 保持线性。image 节点可用 space 显式声明 linear_srgb 或 acescg。需要原图透明度时，使用与 sample 相同的 image、coord、period 和 blur 参数新增 sample_alpha 节点，将它连接到 opacity。heightfield 可用单 R 的 EXR，应用 amplitude 后按米建模。材质图 height_mm 按毫米导出并用于原有切线法线计算。linear_color 也可指定 acescg，按 AP1 D60 至线性 sRGB D65 的定点矩阵转换后合成。未实现全程 ACEScg 工作空间。BRDF 反射率要求 [0,1]，自发光支持负值和 HDR。

原样存取用独立 texture 作业。以下内容保存为 transfer.json，运行 `mandrel texture transfer.json`。PNG 在这个命令中按线性码值处理。GPU 固定为硬件，文件输入和输出路径必须不同。自动选择时后缀不匹配会返回候选与所需后缀。

```json
{"input":"light.exr","output":"reloaded.exr","precision":{"mode":"float32","gpu_bytes":1048576}}
```

原样同格式保留有限位模式，拒绝 NaN、Inf、混合类型、深层、多段和压缩 EXR。处理路径使用 Q127.128 宿主参数、Q31.32 材质图与 HDR、Q4.27 BRDF 与既有整数查表，无法保证所有有限值参与运算均无损。binary16/32 使用整数规格化和最近偶数舍入，进位跨指数段，HALF 次正规数使用 2⁻²⁴ 网格，超过 65504 拒绝。图集生成时整数 UAV 写入 binary32 位模式，经兼容复制至真实 FLOAT 纹理后读回。采样时在 FLOAT 上创建 Mip 链，再复制到 UINT，着色器按整数解码及过滤。使用按覆盖质心选择的扩边供体，颜色在预乘域缩小，切线法线重归一化。显示与线性路径共享光照代码。现有质量指标仍用 16 位代理量，不可作为浮点精度证据。未新增依赖或第三方资产。

## MCP 与复验

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"load","arguments":{"path":"plate.json"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bake","arguments":{"args":["--adapter","hardware"]}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"render","arguments":{"args":["-o","light.exr","--sample","float32","--adapter","hardware"]}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"texture","arguments":{"path":"transfer.json"}}}
```

运行 `pwsh -File acceptance/rgba-run.ps1` 创建唯一目录，保存基线、源码与输入输出 SHA256、定向测试、原始和词元审计、设备及新进程证据。使用自建图样，无需外部模型。源码审计会标出新增 DXGI FLOAT 存储格式，保持原检查退出码。主程序历史反汇编未通过，运行时 DXIL 和 DXBC 检查继续执行。独立留出待审。
