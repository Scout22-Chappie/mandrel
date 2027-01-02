# 质量配置：先选用途，再看测量证据

**implemented**：原生 JSON / Rhai 工程的 CLI `check`、MCP `check` 和 Studio 原生 `finish_asset` 支持同一套 Profile。它们检查当前求值结果，不修改模型，不把创作建议作为导出前提。未执行检查的普通导出报告 `quality_status: "not_checked"`；检查通过也不等于图像对齐、动画全时段验证或制造认证。

## 直接运行

在一个可写的新目录中运行 PowerShell，`mandrel` 应在 PATH 中。以下工程只有一个纯色零件，既没有 `grade` 也没有贴图。工程坐标是米，规则尺寸是毫米。

```powershell
@'
{"materials":[{"id":"plain","color":[100,130,150]}],
 "parts":[{"part_id":"a17","material":"plain","shape":{"type":"box","size":[6,2,8]}}]}
'@ | Set-Content -Encoding ascii asset.json
@'
{"preset":"engineering","presets":["game_lowpoly"],
 "rules":{
   "width_mm":{"target":"a17","threshold":[5999,6001]},
   "triangles":{"scope":"scene","threshold":{"max":10},"severity":"warning"},
   "vertices":{"scope":"part","threshold":{"max":7},"tolerance":1},
   "duplicate_vertices":{"enabled":false}
 }}
'@ | Set-Content -Encoding ascii check.json
mandrel check asset.json --profile basic
mandrel check asset.json --profile check.json
mandrel export asset.json -o ordinary.mgb
```

第二个命令的三角形数为 12，超出上限 2，属于警告；顶点数 8，偏差 1 在容差内。把 `warning` 改为 `error` 会使 `check` 返回非零退出码，仍可独立运行普通导出。对同一工程执行 `mandrel check asset.json` 或 `mandrel check asset.json --profile legacy` 会触发原来的严格检查，不会因为模型简单就禁止 `inspect`、编辑或导出。

**Studio**：沿用上面的文件。`profile` 本身即请求检查；失败时不发布目标文件。原生交付使用新的 MGB/MOBJ 路径。

```powershell
@'
[{"op":"native_open","path":"asset.json"},
 {"op":"finish_asset","profile":"check.json","without_maps":true,"path":"checked.mgb"}]
'@ | Set-Content -Encoding ascii job.json
mandrel studio job.json
```

**MCP**：启动 `mandrel mcp`，在同一连接逐行发送以下 JSON-RPC 请求。检查针对连接中已求值的工程。需要逐条证据时使用 `full`，读 `result.structuredContent` 与 `result.isError`。

```jsonl
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"new","arguments":{"path":"session.json","project":{"materials":[{"id":"plain","color":[100,130,150]}],"parts":[{"part_id":"a17","material":"plain","shape":{"type":"box","size":[6,2,8]}}]}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"check","arguments":{"args":["--profile","check.json"]},"_meta":{"mandrel":{"mode":"full"}}}}
```

## 层次与适用范围

- **基础数据正确性**始终生效。解析、索引和引用、数值范围、材料参数、格式表达能力及操作自身的前提由原来的加载与求值过程检查，不能用 `enabled:false` 绕过。`basic` 不要求一定复杂、有纹理、使用多种材料或属于某种生物。
- **工程**和**创作**均按规则启用。即使工程有 `grade`、在 `models` 目录下或带骨架，自定义 Profile 也不隐式继承 `production`、`character` 或旧的原始控制笼限制。规则在绑定姿态下使用求值后的世界变换；同一共享网格的不同实例按零件分别计数。
- **兼容入口**：省略 `--profile`、指定 `legacy` 或使用 `{"preset":"legacy"}` 均执行原始 0.6.1 流程，包括原始控制笼限制、等级、几何与材质门槛以及相应贴图检查。`--geometry-only` 只省去旧贴图检查。`--adapter hardware` 的新鲜 GPU 质量检查属于旧流程，不能与非 `legacy` 配置混用。`legacy` 不能和其他预设或覆盖项混用。
- **partial**：原生实体建模仍需满足实体内核的封闭、定向、有效法线和非退化条件。原生 UV 图集生成仍验证展开、可表示性和重叠；在工程中显式声明的 `checks`、`fits`、`assembly_tolerance` 和形状自身条件也照常执行。关闭 Profile 里的同名诊断不能让无效实体穿过布尔或图集构造。单面、开口、布片或重叠装饰可通过 Studio `open` 打开交换资产并独立 `save`；不要为了检查把它们强制导入原生实体。这里的 Profile 不直接检查任意交换网格，交换网格诊断与修复见 [Studio](STUDIO.md)。
- **审计边界**：原有 `quality_gate` 中的 2,000/4,000 与 30,000/60,000 顶点/三角形下限、裸基元面积、曲率与活跃顶点、BRDF 差异、纹理统计、特定区域及比例要求都不是普通资产的基础合法性条件。原有 `human`、`portrait`、`archetype: non_human` 仍要求各自的生成输入和配套数据；头部、躯干、附肢数与动作等专用验收没有进入通用规则。普通材质允许纯色；使用程序图、各向异性或纹理层时仍需相应烘焙配置，光学和 BRDF 的物理取值范围仍有效。

## 选择与组合预设

`--profile` 接受下表中的名称，或者严格 JSON 文件路径。同名文件请显式使用 `./basic` 等相对路径。以下新预设为可修改的起点，并非行业标准。表中未注明的规则严重程度是 `error`。`production`、`character` 仅复用部分原始指标；需要复现完整 0.6.1 门槛时必须用 `legacy`。

| 名称 | 启用的规则 |
| --- | --- |
| `basic` | 仅基础数据检查 |
| `custom` | 从空规则集开始，可直接写 `rules` |
| `engineering` | 流形、退化面、法线方向、自交、UV 重叠、蒙皮权重；重复顶点为警告。不强制封闭 |
| `manufacturing` | `engineering` + 封闭、外向实体、碰撞；最大边高比超过 8 警告 |
| `print` | `engineering` + 封闭、外向实体、碰撞、采样壁厚至少 1 mm |
| `game_lowpoly` | 三角形不超过 10,000；材料超过 4 警告；蒙皮权重 |
| `game_highpoly` | 三角形不超过 1,000,000；材料超过 32 警告；蒙皮权重 |
| `stylized` | 最大零件面积占比低于 1/5 或 BRDF 种类超过 8 时警告 |
| `realistic` | 已烘焙底色亮度标准差至少 0.65；BRDF 少于 2 种时警告 |
| `character` | 顶点至少 30,000、三角形至少 60,000、裸基元占比至多 0.15、BRDF 至少 6 种、蒙皮权重；不假定固定肢体数或名称 |
| `architecture` | 流形、法线方向；最大边高比超过 100 警告 |
| `organic` | 自交；最大二面角超过 90° 或角度分布熵低于 1 bit 时警告 |
| `production` | 顶点至少 2,000、三角形至少 4,000、裸基元占比至多 0.95、BRDF 至少 2 种 |
| `legacy` | 原始严格流程，不允许覆盖 |

先应用 `preset`，再按 `presets` 数组顺序合并，后一个预设只替换同 ID 规则；最后应用 `rules`。同名覆盖项继承预设的严重程度和阈值，其他规则不受影响。`rules` 可以是以规则 ID 为键的对象，也可以是带 `id` 的数组；数组中的同 ID 项分别执行，各自基于预设，不互相继承。以下配置可直接保存为 `limits.json` 后运行 `mandrel check asset.json --profile limits.json`：

```json
{
  "preset":"production",
  "rules":[
    {"id":"bare_area_ratio","enabled":false},
    {"id":"vertices","threshold":{"min":8}},
    {"id":"triangles","threshold":{"max":12}},
    {"id":"brdf_count","threshold":{"min":1}},
    {"id":"height_mm","target":"a17","threshold":2000,"tolerance":1}
  ]
}
```

| 选项 | 语义 |
| --- | --- |
| `enabled` | 默认 `true`；`false` 移除该项，不运行其测量，也不会为了它加载贴图 |
| `severity` | `error`、`warning`、`info`；只有 `error` 的不满足或无法测量会阻断本次质量检查。基础错误和损坏的贴图文件仍是错误 |
| `threshold` | 推荐 `{"min":下限,"max":上限}`，两者至少其一，也可写 `[下限,上限]`。数值沿用原有单侧阈值的方向；没有默认值时表示精确目标。上下界均包含端点，非负且有序 |
| `tolerance` | 与实际值同单位，非负，默认 0。`error` 是到原区间的绝对距离，`error <= tolerance` 即满足 |
| `scope` | `scene` 对所选集合汇总，`part` 逐零件，`pair` 对所选集合内每一无序对。每种指标可用的范围见下表 |
| `target` | 精确的零件 ID 或非空 ID 数组；默认全部。使用展开后的 ID，不作模糊匹配 |
| `exceptions` | 排除的零件 ID 数组，默认空；选中后再排除。未知 ID、重复 ID、空选区或缺少必需的一对对象会报错；全局碰撞在单零件时无待测对 |

## 规则 ID 与读数

工程和创作层可以自由混用。以下是未从预设继承时的默认值；没有列出默认阈值的指标需显式提供 `threshold`。布尔指标以 1 表示真、0 表示假。

| 规则 | 范围 | 实际值与默认限值 |
| --- | --- | --- |
| `closed`、`manifold`、`orientation` | `part` | 无边界、每边至多两面且每顶点只有一个面扇、闭合且绕序一致并有正的总体有符号体积；默认各 ≥ 1 |
| `self_intersection` | `part` | BVH 是否发现相交面，默认 ≤ 0，报告第一对面 |
| `duplicate_vertices`、`degenerate_triangles`、`normal_direction` | `part` | 同位置多余顶点数、零面积三角形数、与面方向不一致的角法线数；默认各 ≤ 0 |
| `max_edge_altitude_ratio` | `part` | 最长边与对应高的最大比值，默认 ≤ 8 |
| `width_mm`、`height_mm`、`depth_mm` | 默认 `part`，也可 `scene` | 世界轴对齐包围盒的 X/Y/Z 长度，mm |
| `wall_thickness_mm` | `part` | **experimental**：每面重心沿内法线发射一条射线，到首次命中的最短弦长，mm；开口、方向异常或缺失命中时不作通过结论 |
| `contact`、`collision`、`gap_mm` | `pair` | 分别为不穿透且面距为零（默认 ≥ 1）、是否穿透（默认 ≤ 0）、无符号表面距离 mm。要同时禁止嵌套或穿透需组合 `collision` 与 `gap_mm`。范围以外的包围盒直接给出无碰撞证据并合并报告 |
| `uv_overlap` | `part` | 原生 UV0 图集生成时验证并记录的重叠比例，默认 ≤ 0；同一图集所有者的共享实例不重复视为冲突 |
| `skin_weights` | `part` | 权重不在 [0,1]、和偏离 1 超过 1/100000 或正权重指向非法关节的顶点数，默认 ≤ 0。无蒙皮时总样本数为 0，不要求必须有骨架 |
| `cloth_strain` | `part` | 原生布料主纱线峰值应变，默认 ≤ 0.1；应使用 `target` 指向有纸样数据的零件 |
| `vertices`、`triangles`、`materials`、`brdf_count` | 默认 `scene`，也可 `part` | 共享顶点数、三角形数、实际使用的不同材料数、按原检查的粗糙度/金属度/不透明度/清漆系数向量距离 ≥ 0.075 依次区分的 BRDF 数 |
| `roughness`、`metallic` | `part` | 所分配材料的粗糙度、金属度因子，不是纹理均值 |
| `max_dihedral_deg`、`curvature_entropy` | `part` | 相邻面法线的最大夹角（默认 ≤ 90°）；将相邻面夹角按 10° 分成 18 组得到的分布熵，bit，不等于旧版顶点曲率熵 |
| `vertices_per_m2` | `part` | 顶点数除以世界表面积，个/m² |
| `bare_area_ratio`、`visual_hierarchy` | 默认 `scene`，也可 `part` | 裸基元面积占比、最大零件面积占比；只提供几何证据，不判定美感 |
| `height_ratio` | `part` | 全场景世界 Y 高度除以目标零件 Y 高度。可用于自定角色比例，不假设特定人体或区域 ID |
| `texture_detail` | `part` | 当前已保存底色图的有效覆盖区亮度标准差，以 8 位等效色阶计，默认 ≥ 0.65。复用图集归属、纤维透明度过滤与原始 8/16 位读数。不能与 `--geometry-only` 同用 |

## 原有零件、装配与轴线要求

**implemented**：旧的 `kind` + `parts` 文件可以直接传给 `--profile`，不用先通过等级门槛。也可把完整旧文件放在新 Profile 的 `requirements` 字段下，叠加新的 `rules`。这是单独的严格合同，不会被 `rules` 中同名项覆盖。以下文件可配合上面的 `asset.json` 使用：

```json
{
  "kind":"industrial",
  "parts":{"a17":{"size_mm":[6000,2000,8000],"tolerance_mm":0,"material":"plain","roughness":[0,1],"metallic":[0,1]}},
  "axes":[{"part":"a17","origin_mm":[0,0,0],"direction":[0,1,0],"ring":[0,1,2],"radius_mm":5000,"tolerance_mm":0}]
}
```

`parts` 必须精确覆盖全部求值零件。`kind` 支持 `industrial`、`organic`、`character`、`apparel`、`assembly`、`stylized`；`organic`、`stylized` 必须逐零件提供 `max_dihedral_deg` 和 `min_vertices_per_m2`；`apparel` 要求布料或毛发数据；`assembly` 需要 `gaps`，如 `[{"a":"a17","b":"b_5","range_mm":[999,1001]}]`（两个 ID 必须都存在）。轴线 `ring` 是当前拓扑中至少三个不同的零起点顶点索引，只验证所列站点相对指定轴的径向误差。零件合同还检查自交、穿透及已有布料应变标准，保留原有 `profile_*_mismatch` 错误码和 `parts`、`contacts`、`axes` 证据。

## 结果、精度与边界

成功读取 `quality_gate.profile`；规则阻断时读取 `error.code: "quality_profile_failed"` 下的 `error.details`。`basic` 是已通过原生构造的样本计数，`summary` 汇总可配置规则，`measurements` 每项含 `rule_id`、`layer`、`affected_objects`、`actual`、`expected`、`error`、`tolerance`、`severity`、`status`、`passed`、`location`、`suggestions` 和 `auto_repairable`。状态为 `pass`、`within_tolerance`、`fail` 或 `unverified`；无法可靠测量时不填造数值。旧合同按首个不满足项返回错误，附加证据在 `details.measurement`。检查不会自动焊接、封口、替换材料或改动设计，故该入口报告 `auto_repairable:false`。复查时固定工程、参数与配置文件，可比较 `input_fingerprint`。每次最多输出 65,536 个新式测量项，超过返回 `quality_budget_exceeded`，可缩小目标集合。

- **implemented**：阈值、世界变换和距离使用原有 Q127.128。十进制解析及定点乘除对半远离零，单次舍入不超过半个最低有效位；这不是累积几何误差上界。数量是整数，精度不足、溢出或坏引用不得作为通过理由。亮度标准差使用整数矩计算，在 10⁻¹⁵ 个 8 位色阶处向下截断后比较；不是全套 PBR 或美学评分。
- **partial**：相交、间隙和穿透基于离散三角面与现有 BVH，不含连续动画碰撞。`location.solid` 说明哪些面集可作实体包含判定。二面角与分布熵复用定点三角函数和对数，是描述性测量，不是曲率的区间证明。
- **experimental**：壁厚采样预算为每个三角面一次；报告给出最薄样本的面索引和样本数。面内更薄处可能遗漏，无全局误差界，`continuous_minimum_certified:false`。`print` 不是切片、支撑、材料或机器适配的制造保证。
- **unsupported**：此 Profile 入口不自动修复，不把旧等级内部所有专用解剖学检查拆成通用可调规则，不对任意导入网格作原生实体认证。没有烘焙贴图时可单独检查几何和材质因子，不会将缺图声称为有细节。
