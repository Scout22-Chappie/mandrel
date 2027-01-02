# Mandrel 原生参数与装配约束

`solve_constraints` 是 Studio 对静态 JSON 工程的显式求解命令。用 `set` 修改驱动量，并在**同一次操作**中求解其他字段。它不监听普通 `native_edit`；另行修改工程后，需再次调用求解。模型没有通过创作质量评分也能编辑和保存。

| 状态 | 范围 |
|---|---|
| implemented | 原生数值字段、具名图、线性联动、变量界限、硬/软分层、错误回滚、撤销/重做、会话回放。|
| partial | 多对象静态装配、几何关系和自由度分析。自由度来自局部线性化，不代表所有构型。纯参数图可局部求解，涉及实体或锚点时保守使用全图。|
| experimental | 非线性联解、接触和曲面投影。依赖初值、探针和模型条件，不保证存在解或找到全局最优解。|
| unsupported | 在此入口直接编辑导入的网格、骨骼或 `motion` 时间轴；运动全过程证明；自动排出已相交的实体；任意连续曲面误差证明。|
| not_verified | 未给出的资产、姿态及制造公差。求解器不签发制造或外观合格证明。|

## 从两个文件运行

将下列工程保存为 `assembly.json`。尺寸用米。`w` 是可调宽度，`x` 是两个支点到中线的距离。形状和负方向位置沿用原生表达式。

```json
{
  "params":{"w":{"default":10,"min":6,"max":20},"x":4},
  "materials":[{"id":"m","color":[116,138,193]}],
  "parts":[
    {"part_id":"panel","material":"m","shape":{"type":"box","size":["=w",1,4]}},
    {"part_id":"left","material":"m","translate":["=0-x",-3,0],"shape":{"type":"box","size":[1,5,1]}},
    {"part_id":"right","material":"m","translate":["=x",-3,0],"shape":{"type":"box","size":[1,5,1]}}
  ]
}
```

保存以下数组为 `job.json`，在同目录执行 `mandrel studio job.json`。也可在 MCP 同一连接调用 `studio`，把数组放入 `commands`。输出文件名应未被占用。

```json
[
  {"op":"native_open","path":"assembly.json"},
  {"op":"solve_constraints","name":"layout",
   "variables":{"w":{"pointer":"/params/w/default","locked":true},"x":{"pointer":"/params/x","range":[1,10]}},
   "constraints":[{"id":"margin","kind":"linear","values":[2,1,"w",-2,"x"]}],
   "set":{"w":14},"local":true},
  {"op":"preview","command":{"op":"solve_constraints","name":"layout","set":{"w":12}}},
  {"op":"native_query","pointer":"/params/x"},
  {"op":"solve_constraints","name":"layout","set":{"w":16}},
  {"op":"native_save","path":"adjusted.json"}
]
```

这里 `w - 2x = 2`。第一次求解应得 `x=6`，预演会给出 `5` 但不提交，查询仍为 `6`，最终提交 `7`。用 `mandrel inspect adjusted.json` 查看实际支点位置及表达式求值结果。要保存约束图，另用下面的命令作为最后一步替代 `native_save`：

```json
{"op":"session_save","path":"layout.session.json"}
```

`session_save` 保存可回放命令及状态指纹，原始输入文件仍须可用。把以下数组另存为 `resume.json`，执行 `mandrel studio resume.json`。`native_save` 只保存已求值的数值修改和原工程表达式，不写入 Studio 约束图。

```json
[
  {"op":"session_load","path":"layout.session.json"},
  {"op":"solve_constraints","name":"layout","set":{"w":18}},
  {"op":"native_save","path":"resized.json"}
]
```

## 输入、范围与持久性

- 首次提交 `variables` 和 `constraints`，可给 `name`。同名图不可覆盖；复用只给 `name`，需要不同定义时换名。图随 Studio 修订、`undo`、`redo`、检查点和回放保留；匿名图仅本次求解有效。用 `describe_operation` 查询 `solve_constraints` 的输入结构。
- 变量名按原生参数标识符规则：ASCII 字母或下划线开头，其余可带数字。`pointer` 指向已存在的数值：`/params/名称`、`/params/名称/default`、`/parts/...`、`/templates/...`、`/instances/...`。每个指针只能绑定一次。公式字符串不可覆写，改其驱动量。模板修改会影响共享实例。离散索引、采样数等整数参数不是连续变量；即使数值可读，非整数写回仍会被原生类型检查拒绝。
- 复用时检查指针路径上的 `part_id`、`id`、`template`、`type`。所属对象改变或路径失效时返回 `binding_invalid`，不会自动猜测新对象。**不带 ID 的数组元素没有持久身份**：重排前建议绑定 `/params` 或锚点，重排后用新图重新定位。其他图不会作为常驻约束隐式参与本次求解，关联条件应放入同一个图。
- `set` 里的键固定本次输入（包括 `locked:true` 的变量），未提供的变量从工程读入；`locked` 默认 `false`。可给变量 `range:[下限,上限]`，下限须小于上限；与原生参数 `min/max` 取交，输入必须在界内。`probe` 是正的单边差分步长，默认 `2^-26`，单位与字段相同。接近上界时用反方向或区间内的步长。
- `local:true` 要求非空 `set`。按约束共享变量形成的连通分量选择自由列，其他字段不动，仍检查所有硬条件。若依赖 `@部件:锚点` 或 `parts`，表达式、模板、父子关系可能跨分量，故使用全部未锁定变量。锚点、实体观测只支持依赖已内嵌的静态工程；原生场景增量求值，仍须能生成有效几何。`native_open` 不支持已绑定骨骼或 `motion` 的工程。
- 最多 128 个变量、2048 条规则且展开后最多 2048 个标量残差，`points`、`parts`、`values` 元素总数不超过 16384。`budget:{"iterations":32,"evaluations":1024}` 是默认值，上限分别为 128、4096，下限为 0。初始测量、每个自由列的探测、每次候选试算均消耗一次 `evaluations`；最终线性化也要计数。`iterations` 限制接受的更新轮数，不是墙钟时限。最终一次 `native_edit` 的工程生成不计入试算数。

## 规则表

每条规则需要非空且唯一的 `id` 和 `kind`。`values` 是数值或变量名数组，`points` 为 `[x,y,z]` 或 `"@部件:锚点"` 数组，坐标分量也可用变量名。`parts` 是原生部件 ID 数组。只传表中列出的参数，不用的数组省略。锚点使用生成后的世界坐标；普通坐标按同一坐标系解释，不自动跟随字段所属对象。长度为米，角度为度；标量关系按数值原单位，不自动换算。

| `kind` | 参数及语义 |
|---|---|
| `linear` | `values:[目标,c1,x1,c2,x2,…]`，各项乘积之和等于目标，至少一项。|
| `fixed_size`、`equal_radius` | `values:[a,b]`，两者相等；半径不得为负。|
| `ratio`、`linkage` | `values:[a,b,k]` 表示 `a=k*b`；联动再接偏移 `c` 表示 `a=k*b+c`。|
| `range` | `values:[量,下限,上限]`，闭区间，可用于运动限位。|
| `coincident`、`concentric` | 两点重合。同心也可传四点，比较两对直径端点的中点。|
| `collinear`、`coplanar` | `points` 前两点定义直线或前三点定义平面，后续至少一个点位于其上。|
| `parallel`、`perpendicular`、`coaxial`、`equal_length` | 四点按顺序分成两条线段。平行和同轴允许反向。|
| `tangent` | 三点 `[前,接点,后]`，比较相邻段的有向单位切向，不推断曲面相切。|
| `fixed_distance`、`fixed_angle` | 两点距离或三点夹角（中间点为顶点），`values:[目标]`；夹角范围 0 至 180 度。|
| `equal_angle` | 六点分成两个连续的三元组，每组第二点为顶点。|
| `symmetry`、`centered` | 分别为 `[a,b,镜面原点,法向终点]`、`[中心,a,b]`。|
| `uniform_distribution`、`point_on_line` | 三个及以上有序点等位移；或 `[点,直线上两点…]`，直线无限延伸。|
| `curve_fit` | `values` 为 `[0,1]` 内的归一化站位；`points` 先放同数量样本，再放 4 至 64 个开放均匀三次 B 样条控制点。只比较给定站位。|
| `point_on_surface`、`surface_fit` | `parts:[表面]`；分别给一个或多个点，比较实际三角面最近投影，非连续贴合保证。|
| `minimum_gap`、`maximum_gap` | 两点或 `parts:[a,b]`，`values:[非负间隙]`；实体使用变换后三角面距离。|
| `containment` | `parts:[实体]`，一个或多个采样点位于内部或边界。只验证给出的点。|
| `contact`、`non_penetration` | `parts:[a,b]`，前者还要求面间距为零。实体间隙与接触要求封闭正体积，沿用现有 BVH 穿透及包含判定；穿透不可用软权重豁免，初始穿透直接冲突。|
| `path_length` | `values:[长度]`；给折线 `points` 或 `parts:[路由件]`。折线不计圆角，路由使用实际生成的离散中心线，包含插入段。|
| `minimum_bend_radius` | `parts:[路由件]`，`values:[最小半径]`，读取原生 Hermite/螺旋路由的弯曲半径报告，不从离散拐角猜测半径。|
| `port`、`ball_joint` | 均用两个锚点。端口要求原点重合、法向相反；球关节只要求原点重合。|
| `hinge`、`revolute` | 两个锚点按端口配合，允许绕第一端口法向旋转；可用 `values:[角度]` 约束切向转角，按一周周期判定姿态。|
| `slider` | 两个锚点的法向相反、切向一致，沿第一法向平移；可用 `values:[行程]` 指定有符号位移。|

## 收敛判据和失败处理

`hard` 默认为 `true`，`priority` 默认为 0，范围 0 至 255，越大越先；所有硬层先于软层。同一层最小化加权残差平方和，`weight` 默认为 1，必须大于 0。后续层在先前层的线性化零空间中求步长。`tolerance` 默认 `0.000000001`，允许为 0，按**每个标量残差的绝对值**判定。单位方向的点积、叉积或向量差是无量纲数，装配规则同时对位置分量和方向分量应用该容差。不同单位的软约束应自行选择权重。

采用原有 Q127.128 定点算术，分辨率 `2^-128`。乘除就近舍入，中点远离零，平方根取最近格点；角度沿用定点 `sin_cos`、`atan2`。按变量名及规则 ID 确定顺序，列主元最小二乘按列平方范数相对阈值 `2^-52` 判秩。保持初值未被有效方向改变的分量，不随机重启。每轮至多 16 次试算，从整步开始减半，按优先层比较目标并限制在变量范围内。零方向、算术溢出、无效几何或耗尽预算不会被当作通过。

- `constraints[].max_abs_residual` 和 `error_bound.upper` 分别是最终定点观测中本规则及所有硬规则的最大分量误差。它们约束**求值后的残差**，不含连续实数解、未知几何、固定采样间的误差或加工误差。`path_length` 的路由长度不是解析弧长。
- 成功必须 `hard_met:true`，且全部软规则达标或经范围投影后的建议步幅对每个变量都不超过 `10^-18 * max(1,|当前量|)`。后者为 `stop:projected_stationary`，`soft_met:false` 表示仍有偏好未实现。不是全局最优性证明。
- `status:satisfied` 为硬残差零，`within_tolerance` 为非零但在容差内。`dof` 是本次自由列数减硬雅可比秩，有剩余自由度时为 `underconstrained`；非零导数硬行多于秩时标记 `overconstrained`，即使冗余条件彼此兼容也会出现。两者并存时以欠约束为主状态，同时返回两个布尔字段。向量约束可产生相关分量；秩受探针与奇异姿态影响。
- 无解或未验证走 Studio **错误**通道，不提交当前批次。看 `error.details.status`：`conflict`（如标量界限矛盾、锁定输入不满足、初始穿透）、`not_converged`（找不到改善步，不证明无解）、`unverified`（退化或无法可靠求值）、`budget_exceeded`（资源或次数上限）。原生字段无效、对象重排、拓扑冲突等也保留原生错误码。先修复引用、改初值或调整变量范围；只有预算不足才考虑提高预算。不要把失败结果写回工程。

公开接口回归：`cargo test --test universal_solver`。场景包括四腿联动、双孔边距、端口移动后定长路由、墙体与门窗部件位置、偏心铰链连接，以及预演、回放、失败回滚和精度状态。墙体样例验证布局，不含开洞施工检查。
