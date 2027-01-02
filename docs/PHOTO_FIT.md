# 自建人像与标注拟合

## 输入边界

不带照片时直接使用原生 portrait 或 humanoid 数学模型、雕刻、骨骼和 morph。使用照片时只接收用户有权提供的 JPEG 或 PNG。图像、标注、生成的人像都保存在忽略目录。禁止下载人头模板、扫描网格、肤色贴图库或第三方人物照片。拟合不调用人脸识别、神经网络或外部 DCC。JPEG 采用纯 Rust 的 [zune-jpeg](https://crates.io/crates/zune-jpeg)，锁定版 0.5.19 和其依赖 zune-core 均可按 MIT、Apache-2.0 或 Zlib 使用，未复制解码器源码或测试图片。

输入为已摆正方向的 sRGB 图像。PNG 使用 8/16 位 RGB(A)，JPEG 使用解码后的 RGB。每张不超过 16,777,216 像素。EXIF 旋转、镜头畸变和色彩配置需在标注前处理。投影为针孔或正交。相机外参、主点、焦距与尺度由操作者提供，可标记为估计。没有自动相机标定或语义点检测。

## 工作流

单张图已有目标边线，且允许假定厚度和相机深度时，使用 [Studio 单图命令](STUDIO.md#单图红线与灰模)。`project` 和 `unproject` 与这里共享相机坐标和投影。单图可固定深度或指定相交平面。预览的裁切、非均匀缩放、DPI、超采样和径向变换用 `image_coordinates` 双向换算，验收仍用原图。真实镜头需在输入前完成标定和图像校正。下面的人像地标拟合及 Studio 多视角 `fit` 的独立观测要求保持不变。

锁定红线只表示批准参考。若有独立解析真值，在冻结前用 `image_evidence.path` 提供与该图指纹对应的边缘，分别查看 `redline_to_image` 和 `model_to_image`。两次各偏 0.375 px 的同向偏移叠加后，模型对图像偏差为 0.75 px。即使模型对红线达标，图像结论仍为 fail。

```powershell
mandrel landmarks prior.json head
mandrel fit prior.json views.json -o fitted.json
mandrel bake fitted.json --adapter hardware
mandrel inspect fitted.json
mandrel render fitted.json --view macro --camera 0,0,0,38,0 --lens-mm 90 --span .32 --size 960 -o check.png
mandrel render fitted.json --view front --morph blink=1 -o blink.png --adapter warp
mandrel export fitted.json -o fitted.glb
```

prior.json 是可编辑 JSON 工程。portrait 使用 head，humanoid 使用 anatomy，均返回绑定姿态的命名地标、顶点编号和世界毫米。也可对显式 subdiv 和 anatomical_loft 指定顶点编号。通过 pick_pixel 获取 nearest_vertex 后，在 vertices 给它命名。拟合前后不要改变控制笼层数或点序。命令把新的 Wendland 场追加到 warps，保留已有参数与曲线。输出须与工程同目录，避免相对依赖漂移。保存的是形变控制点，几何回放无需照片。

单张标注示意如下，数字只说明格式，需用自己的地标和相机替换。

```json
{
  "part_id":"head",
  "radius_mm":24, "prior_px_per_mm":0.08, "max_offset_mm":6,
  "metric_scale_known":false,
  "views":[{
    "id":"front", "image":"front.jpg",
    "camera":{
      "target_mm":[0,0,0], "principal_px":[480,480],
      "yaw_deg":0, "pitch_deg":0, "roll_deg":0,
      "calibrated":false,
      "lens":{"kind":"perspective","distance_mm":800,"focal_px":2400}
    },
    "marks":{
      "ala_l":{"pixel":[545,606],"weight":0.9},
      "chin":{"pixel":[480,856],"weight":0.7,"normal":[0,1]},
      "nape0":null
    }
  }]
}
```

- 坐标从图像左上角起，像素中心为半整数。Y 向下。相机从世界 +Z 朝目标，正 yaw 向 +X，正 pitch 向上。相机局部滚转在 yaw 和 pitch 之前应用。正交改用 `{"kind":"ortho","px_per_mm":3}`。
- 视图间使用相同语义 ID。null 或省略表示不可见。权重范围为 (0,1]。给出二维单位 normal 时仅拟合轮廓法向距离，不约束切向滑动。holdout 为 true 的相机只参与最终误差统计。
- 对每个地标求联合加权重投影误差与先验位移惩罚的最小值。prior_px_per_mm 越大越倾向保留原形。越过 max_offset_mm 立即失败。求解结果通过紧支撑场传播给细分网格，在生成的真实表面上重新测量像素 RMS。头像原有的眨眼目标也使用这些场，人体不会自动调整服装和骨长。按需执行 `mandrel check` 检测角色结构、比例、曲率和贴图，检测结果不限制普通导出。
- full_rank 只表明局部投影雅可比提供三个方向的约束。未知相机、真实尺度、遮挡背面及单视深度都可能产生多解。像素误差不能证明身份、绝对尺寸或皮肤外观准确。
- portrait 可加 `"brows":{"material":"umber","rise_mm":[13,13.6],"arch_mm":[4,4.5]}` 和 `"ear_material":"ear"`。眉弓沿变形后的额部采样。左右顺序为负 X 和正 X。自定义眉毛与同名毛发不能同时使用。

## 可选照片着色

在 [材质图](MATERIALS.md) 中定义 image 节点，设 delight 为 true，禁用 quilt。photo_blend 是颜色节点。base 引用程序化底色，views 为 1 到 8 个对象，每项有 image 节点 ID、与拟合相同的 camera、线性三通道正增益 gain 和 (0,1] 的 weight。可以把结果通过 mask 限制到选定区域。图像路径相对工程解析。输出时用绑定表面世界坐标、相机视锥、法线朝向、全场实体 BVH 遮挡和边缘羽化加权。遮挡处保留程序底色。跨视角依赖使独立烘焙缓存失效。

去照明按线性亮度的局部均值估计低频光照，并抑制极暗和过曝样本。遮挡测试不含毛发卡片，镜面高光、投影阴影或接缝仍可能残留。照片不用于恢复粗糙度、厚度、法线或隐藏几何。

## 表面光扩散

不透明非金属实体可选 `"diffusion_mm":[2.2,1.1,0.65]`，分别控制 RGB 通道的扩散长度，单位毫米。此值为示例，不代表测量的人体组织参数。使用姿态网格上的集中质量矩阵与余切拉普拉斯，对默认方向主光的辐照度做三次独立的隐式扩散求解。HLSL 在色调映射前修正漫反射，保留微表面镜面项和环境反射。无跨 UV 岛断层，不跨不相连的表面传光。它近似表面下的横向光传输，尚未模拟多层组织体散射、任意灯具或完整光谱。标准 GLB 保留烘焙 PBR，不导出此实时效果。相关背景可参阅 [Separable Subsurface Scattering](https://doi.org/10.1111/cgf.12529)，这里采用曲面离散求解，未引入论文素材。

### 连续距离与拟合目标

红线追踪按线段长度设置法线采样密度，在像素中心之间比较颜色、亮度和覆盖率。透明 RGB 不作观测。方向按直立、无畸变输入约定，未知镜头、外参或实际比例需单独标定。自动分割只提议边界，审核后才能锁定。

`target_rms_px` 使用双向顶点距离统计。原协议仅诊断，新低层参数 `optimize_rms:true` 或 fit_auto 指定目标后，几何达标仍继续尝试降低 RMS，要求连续上界不升高，原有硬约束、通过部件和全局检测仍成立。无法改善时返回保留的解与 unmet。目标未提供时不追求额外优化。status 仅表示模型对红线，另查 redline_to_image 和 model_to_image。未经独立标注的图像不能据此认定还原正确。

## 固定相机评价

原格式可使用 `mandrel evaluate-pair job.json` 或 MCP `evaluate_pair` 的 `path`。作业指定原生 `reference`、`candidate`、`adapter` 和非空 `views`。每帧含唯一 `id`、世界相机 `camera`（位置三分量、偏航和俯仰）、`span_m`、`size`、`light_yaw_deg`、布尔 `holdout` 及 `passes`。必须包含 `shaded` 和 `part_id`。通过固定相机比较尺寸、缺失部件、覆盖、颜色、分块结构相似度和材质。标签只区分测量用途，同会话选取的视角不能证明外部留出通过。此评价仍使用原管线的浮点格式。

## 灰模诊断和纹理观察

可在冻结前用 redline_reverse 从当前相机独立绘制模型，再用 redline_compare 对锁定红线双向测量。它只评价投影折线。照片照明、视角相关高光、遮挡区域和推测材质不能作为真实法线、粗糙度、金属度或背面的真值。texture_review 只有在 truth 明确给出对应通道时才计算通道误差。用原有 image_evidence 另行判断模型对图像的精度。
