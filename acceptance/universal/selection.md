# Studio 通用几何选择器（0.6.2）

`selector_query` 只读。`selector_apply` 在一个 `key={node,primitive}` 上生成 Studio 的真实活动区域，后续 `move`、`mesh_edit` 等直接使用。`selector_list` 查看保存的表达式。`selector_frame` 生成屏幕选择凭据。旧 `region`、`select` 和命名选区仍可用。发现参数用 `mandrel describe_operation selector_query`，或在 Studio 发送 `{"op":"describe_schema","name":"selector_query"}`。

## 可运行流程（PowerShell，空工作目录，mandrel 在 PATH 中）

```powershell
@'
o panel
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
f 1 2 3
f 1 3 4
'@ | Set-Content -Encoding ascii panel.obj
@'
[
  {"op":"open","path":"panel.obj"},
  {"op":"selector_query","expr":{"kind":"object","name":"panel"}},
  {"op":"selector_apply","key":{"$step":1,"pointer":"/matches/0/key"},"domain":"edge","save_as":"rim","expr":{"kind":"boundary"}},
  {"op":"selector_query","key":{"node":0,"primitive":0},"domain":"edge","expr":{"kind":"edges","pairs":[[0,1]]}},
  {"op":"mesh_edit","action":{"kind":"split_edge","edge":{"$step":3,"pointer":"/elements/0"},"t":0.5}},
  {"op":"selector_query","selection_ref":"rim"},
  {"op":"selector_frame","size":[1024,1024],"camera":{"calibrated":true,"target_mm":[0,0,0],"principal_px":[10,1010],"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"lens":{"kind":"ortho","px_per_mm":1}}},
  {"op":"selector_apply","key":{"node":0,"primitive":0},"expr":{"kind":"screen","frame":{"$step":6,"pointer":"/frame"},"shape":{"kind":"rectangle","corners_px":[[0,0],[20,1024]]}}},
  {"op":"move","motion":{"kind":"translate","delta_mm":[0,0,125]}},
  {"op":"session_save","path":"edit.json"}
]
'@ | Set-Content -Encoding ascii select.json
mandrel studio select.json
if ($LASTEXITCODE) { throw 'selection failed' }
@'
[
  {"op":"session_load","path":"edit.json"},
  {"op":"selector_list"},
  {"op":"selector_apply","selection_ref":"rim"},
  {"op":"query","key":{"node":0,"primitive":0},"vertices":[0,1,2,3,4]},
  {"op":"save","path":"edited.mgb"}
]
'@ | Set-Content -Encoding ascii resume.json
mandrel studio resume.json
```

验收读数：`rim` 从 4 条边变为 5 条。屏幕框选顶点 0、3；重载后这两点的 `world_mm[2]` 为 125，其余为 0。`session_save` 持久化日志和绑定，重放仍需保留原输入；MGB 单独保存的是资产，不是表达式库。MCP 调用 `studio` 时把同一命令数组放在 `commands` 中。

## 集合与单位

- 提交 `expr` 或 `selection_ref`，二选一。新表达式默认 `domain:"vertex"`，也可指定 `edge`、`face`。来源索引从 0 开始，边以升序端点对表示。没有 key 的新查询返回按 key 排序的 `matches`、匹配图元数 `count`，不跨对象混合索引。指定 key 时返回排序的 `elements` 和总数 `count`。查询及列表按 `offset`、`limit` 分页，默认 256，最大 4096，`next_offset:null` 为末页。
- 所有子表达式先按关联关系转换到同一域再做集合运算，例如面转顶点取三角形的三个顶点，边转面取所有使用该边的面，顶点转面取所有相接面。选择面做差不会先展开为顶点再减去共享边。`selector_apply` 最后才转为顶点；`selected`、`editable` 只显示前 `limit` 个，实际区域不截断。把 `elements` 交给显式 ID 参数前检查 `next_offset`；拆边等操作还要求区域覆盖相邻面。
- `all`；`object` 的可选条件为 `node`、`name`（节点名）、`ancestor`（含自身的子树）、`tag`（节点、网格、图元或材质的 `extras.tags` 数组）、`material`（索引）、`material_name`、`base_color`（线性 RGBA，0 到 1，是材质因子而非贴图或顶点色）。多个条件取交集。`region` 可带旧选区 `name`，省略时动态读取当前区域。`saved` 带 `selection_ref` 引用同域保存式。
- `vertices`、`faces` 用 `ids`，`edges` 用 `pairs`，`loop` 用不重复首点的 `vertices` 闭合边环；这些字面索引要求指定 key。`boundary` 是单面边，`non_manifold` 为超过两面共用的边，`isolated` 为孤立点。
- 世界空间：`bounds` 用 `min_mm,max_mm`，`distance` 用 `from_mm,range_mm`，`near_object` 用目标 `key,range_mm`（到实际三角面的无符号距离，目标允许开放但不允许退化）。按顶点、边中点或三角形重心采样，不代表整个面的距离上下界。`normal` 用 `direction,min_dot` 比较由世界绕序计算的面法线；`area` 用 `range_mm2`；`length` 用 `range_mm`；`curvature` 用 `range`，定义为双面边两侧单位法线的 `1−点积`，平面为 0、直角为 1、反向为 2，不是曲面主曲率。数值范围为闭区间。
- `union`、`intersect` 接受至少两个 `items`；`difference` 用 `base,subtract`；`filter` 用 `input,by`；`invert`、`adjacent` 用 `input`；`expand`、`shrink` 用 `input,steps`（正整数）。点沿边相邻，边共享端点相邻，面共享边相邻。相邻不含原集合，收缩去掉与集合外相邻的元素。`connected` 从 `input` 种子泛洪，可选 `within` 限制可经过的区域。例：`{"kind":"connected","input":{"kind":"faces","ids":[0]},"within":{"kind":"normal","direction":[0,0,1],"min_dot":0.9}}`，配合 `domain:"face"`。
- 生效时 `fixed` 必须是选中顶点子集，`lock_boundary` 默认 false，保留同图元的已有锁和厚度约束。空查询合法，空应用失败。`save_as` 接受未使用的字母数字及 `_.-` 名称，不能覆盖。按 `selection_ref` 每次重新求值；字面索引、固定点或厚度绑定遇到拓扑变化，或者源容器被替换，保守返回 `unresolved`，附候选节点。用 `selector_list` 指定 `selection_ref` 查看定义，再查询当前几何并用新名字绑定。只改变稀疏几何时，语义选择器可继续求值。上限 24 层、256 个表达式（包括引用展开）。

## 屏幕输入

已有 `reference_open` 和 `camera_lock` 时只发 `{"op":"selector_frame"}`。没有参考图时使用示例中的显式相机和尺寸。图像是该相机下的完整原始画面，不是拼图、裁剪图或动画采样姿势。把返回的整个 `frame` 放进 `{"kind":"screen","frame":...,"visibility":"visible","shape":...}`，或用 `$step` 引用。不要在画面失效后把新凭据套到旧像素上。相机、尺寸、参考图或场景几何修订不匹配时返回 `stale_selector_frame`，应重新观察再选。

- `visibility` 是 `visible`（默认）、`occluded` 或 `through`。支持源姿态的可投影不透明三角网；不把半透明、遮罩材质或透视相机后方几何当作已验证的可见性。
- `shape` 可取 `{"kind":"pixel","px":[760,760]}` 或 `{"kind":"mask","pixels":[[760,760],[250,250]]}`。稀疏二值遮罩最多 1,048,576 个有效像素。左上为原点，整数像素按中心 `(x+0.5,y+0.5)` 做深度测试，选中命中的面，再按目标域转换；不是最近顶点。等深共面可同时命中。
- `viewport`、`rectangle`（`corners_px`）、`polygon`（简单闭环 `points_px`，不重复首点）、`stroke`（`points_px,radius_px`，单点为圆刷）按目标域代表点投影，不是覆盖面积测试。坐标为连续像素。
- 沿用 Studio Q127.128 运算、定点舍入和投影，直接按计算结果比较，不作浮点转换。透视深度用倒数插值，遮挡阈值为 0.00000001 mm。数值溢出、未定义法线或不可投影时拒绝操作。不是经区间证明的几何或光栅认证，极接近阈值及轮廓处应按原图复核。

状态：上述 Studio 路径为 `implemented`，验证入口 `cargo test --test universal_selector`；独立视觉验收 `not_verified`。透明度、动画姿势反选和跨源容器自动重绑 `unsupported`。