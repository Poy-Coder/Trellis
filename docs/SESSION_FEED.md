# 让其他桌面 Agent 上报会话

在 Agent 的任务开始、等待确认、执行失败和结束回调中调用 `scripts/trellis_feed.py`。需要 Python 3.8 或更高版本，仅用标准库。脚本写入上报字段，并维护更新时间和等待问题的编号。它不会读取聊天记录、安装插件或修改 Agent 设置。没有回调的工具可由外部脚本调用，也能手动执行。

运行期间建议每 5 分钟以同一来源和会话编号续报 `active`。超过 15 分钟无更新时，桌面端会显示「未上报」，原文件保持不变。结束后及时上报实际结果。不要使用 Hub 为自定义 MCP 客户端分配的 `mcp-` 加 32 位十六进制编号作为文件名。需要认领任务时可[注册独立 MCP 身份](INTEGRATION.md#注册自定义-mcp-客户端)。

## 先用演示目录试跑

在项目根目录的 PowerShell 里依次执行。三个命令使用相同的来源与会话 ID，桌面端刷新后会看到同一会话更新，最后多出一条关联记忆。

```powershell
python scripts/trellis_feed.py --demo --agent writer --name "写作助手" --session s-1 --title "整理产品周报" --workspace "产品组" --state active --detail "已整理本周素材" --messages 8
python scripts/trellis_feed.py --demo --agent writer --session s-1 --state waiting --detail "请确认是否附上原始数据"
python scripts/trellis_feed.py --demo --agent writer --session s-1 --state done --detail "周报已交付" --memory-id weekly-format --memory-title "周报格式" --memory "正文只放结论，原始数据放在附件。"
```

演示模式读取 `data/demo-feeds/writer.json`。正式使用时去掉每条命令的 `--demo`，从第一条开始，文件写入 `data/feeds/writer.json`。如使用其他数据目录，传入 `--data-dir "D:\Trellis\data"`，脚本会自行追加相应子目录。

## 在同一会话中跟踪多项任务

每次调用可以新增或更新一项任务。下面的例子在会话 `s-2` 中建立两项任务，然后将第一项送验，再解除第二项的阻塞。桌面端同步后可在会话详情查看各自的进度。

```powershell
python scripts/trellis_feed.py --demo --agent writer --name "写作助手" --session s-2 --title "制作月报" --state active --task-id draft --task-title "撰写月报正文" --task-status doing
python scripts/trellis_feed.py --demo --agent writer --session s-2 --state waiting --detail "等财务提供数据" --task-id charts --task-title "绘制收入图表" --task-status todo --task-blocked
python scripts/trellis_feed.py --demo --agent writer --session s-2 --state waiting --task-id draft --task-status review
python scripts/trellis_feed.py --demo --agent writer --session s-2 --state active --task-id charts --task-blocked false --task-status doing
```

- `--task-id` 在同一会话内唯一，长度为 1 至 640 个 UTF-8 字节。两个会话可以使用相同任务 ID，更新只作用于当前来源和会话。
- 新增时须填写 `--task-title`。后续可以只改标题、状态或阻塞标记。新任务未指定状态时留空，未指定阻塞标记时默认为 `false`。
- `--task-status` 可选 `todo` 待办、`doing` 进行中、`review` 待验收、`done` 已完成。省略此参数会保留已有任务状态。即使会话以 `--state done` 结束，任务也不会自动标为完成。
- `--task-blocked` 或 `--task-blocked true` 表示受阻，用 `--task-blocked false` 解除。标记任务完成会清除阻塞。

如果客户端直接写入 JSON，把 `tasks` 数组放在与 `sessions` 同级的位置。每条任务的 `session` 都要匹配同一文件内的会话 ID。示例文件如下。

```json
{
  "name": "写作助手",
  "sessions": [
    {"id": "s-2", "title": "制作月报", "state": "active", "updated_at": "2026-12-17T05:00:00Z"}
  ],
  "tasks": [
    {"key": "draft", "session": "s-2", "title": "撰写月报正文", "status": "review", "blocked": false},
    {"key": "charts", "session": "s-2", "title": "绘制收入图表", "status": "doing", "blocked": false}
  ]
}
```

## 更新规则

- 进入 `waiting` 时脚本会生成 `question_id`，只刷新时间时沿用原编号。未指定编号时，变更问题说明或消息数会生成新编号，离开等待状态会清除编号。原端有稳定的问题编号时，可在每次上报同一问题时带上 `--question-id budget-v2`。即使措辞相同，新的一轮也应使用新编号。编号可使用 1 至 128 个英文字母、数字或 `_ . : -`，请勿放入问题原文或敏感信息。
- 直接写 JSON 时可以省略 `question_id`。工作台会参考问题说明、消息数和会话主题。明确的「等财务提供数据」会归到「待处理 → 等待反馈」，「请你确认是否附上原始数据」仍会提醒。涉及多人、任务归属不明或有其他异常时，独立阻塞仍需要查看。
- 每次提供 `--agent`、`--session` 和 `--state`，新会话还需 `--title`。显示名 `--name` 默认采用来源 ID。状态可选 `active` 进行中、`waiting` 待确认、`failed` 失败、`done` 完成、`idle` 空闲或 `unknown` 未知。状态变化时会清空旧说明，可用 `--detail` 写入新说明。
- 同一来源下每段会话使用独立且稳定的 ID。记忆的三个参数需一起提供，同一记忆 ID 会更新原记录，不能借此覆盖其他会话的记忆。文件保存最新状态，不保留版本，也不会自动修改 Hub 任务进度。
- 来源 ID 限 1 至 48 个小写英文字母、数字、短横线或下划线。请避开内置来源 `codex`、`myagents`、`dsh`、`claude-code`、`gemini-cli`、`opencode`、`workbuddy`、`doubao`、系统保留名和 Windows 设备名。`mcp-` 后接 32 位小写十六进制数、`mapped-` 后接 16 位小写十六进制数，分别保留给已注册客户端和本地映射。会话 ID 最长 1024 字节。桌面端最多扫描 64 个 JSON 文件，每个上限 8 MiB。
- 同一脚本的并发写入通过同名 `.lock` 文件互斥，更新采用临时文件原子替换。避免同时用其他程序直接改写。时间自动使用本机 UTC，格式为 RFC 3339。命令行和文件均可能保留明文，请勿传入密码、令牌或完整对话。
