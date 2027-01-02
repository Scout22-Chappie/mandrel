# 从空会话到交付

在仓库根目录用 PowerShell 执行。示例只使用公开命令；Studio 不覆盖文件，重复运行请给 `finish_asset.path` 指定新路径。

```powershell
cargo build --release --locked
$env:Path="$(Resolve-Path target/release);$env:Path"
mandrel skills
mandrel capabilities
mandrel describe_operation scene_query
mandrel inspect examples/universal/scene.json
mandrel check examples/universal/scene.json --profile basic
mandrel studio examples/universal/workflow.json
mandrel query_asset_capabilities target/universal-example.mgb
mandrel convert target/universal-example.mgb -o target/result.glb --dry-run
mandrel convert target/universal-example.mgb -o target/result.glb --verify-after-write
```

[完整批次](../examples/universal/workflow.json) 页读两个对象，以 `$step` 传递游标和修订号，测面距，保存语义选区，预估、预演、执行拉伸，比较修订，再撤销与重做。初始间隙为 1000 mm，沿 X 放大到 1.5 倍后为 750 mm。`validate` 和 `finish_asset.profile` 是这里显式请求的检测；只需交付时可省略二者中的检测。保留参数源用 `native_save`；保留分支和回放用 `session_save`。输出操作放最后，需要多种保存时用同一 MCP 连接依次提交。

## MCP

启动 `mandrel mcp`，在同一连接逐行发送：

```jsonl
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"public-client","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"configure","arguments":{"mode":"compact","transport":"structured"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"describe_operation","arguments":{"name":"selector_query"}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"studio","arguments":{"commands":[{"op":"native_open","path":"examples/universal/scene.json"},{"op":"scene_query","limit":2,"fields":["name","geometry"]}]}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"studio","arguments":{"commands":[{"op":"selector_query","key":{"node":0,"primitive":0},"domain":"face","expr":{"kind":"normal","direction":[1,0,0],"min_dot":0.95}}]}}}
```

保留 `structuredContent.details`，用 `details` 分页展开。兼容旧传输的默认模式仍是 full；配置后 compact/summary、detail/detailed、full 任选。`scene_query.revision` 是场景令牌，MCP `since_rev` 是连接计数，`selector_frame` 是图像选择所需的带相机和尺寸的独立绑定，三者不能混用。

## 如何恢复

执行失败看 `isError` 和 `error.code/message`。Studio 的 `error.details` 给出 `operation`、`location.step`、`object_id`、`part_id`、`parameter`、`actual`、`expected`、`recoverable`、`suggestions` 和 `rollback_status`。`not_started` 表示解析期拒绝，`session_rolled_back` 表示该批内的会话改动未提交，不代表已生成的外部渲染、烘焙或外部进程被撤销。建议命令用于重新查询，不自动执行修复。`unresolved` 时先查候选、明确新绑定；陈旧画面需要重新生成 `selector_frame`。`undo`、`redo`、`checkout` 和 `stack_restore` 用于成功提交后的选择性回退。`estimate_effect` 只比较工作补丁，`preview_operation` 还编码 diff；两者均不提交。

物理显卡可用时运行 `mandrel render examples/universal/scene.json --adapter hardware --size 512 --view multiview -o target/views.png`；已有 MGB 用 Studio `review` 或 `review_auto`。比较视图、深度与实测差异，再由创作者决定是否保留修改。没有图像证据时不要把几何检测写成视觉结论。
