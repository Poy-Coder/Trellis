# 接入 Agent

先按目的选择接入方式。同一个客户端也可以同时使用只读索引和 MCP。Trellis 不会自动把会话中识别出的事项全部写成 Hub 任务。

| 需要什么 | 入口 | 写入位置 |
| --- | --- | --- |
| 查看已有对话、清单和任务 | 启动正式工作台，查看「全部会话」和「任务看板」 | 工作台本地状态，部分记忆原文会进入 Hub 快照 |
| 读取其他客户端的历史 | 「接入设置 → 接入助手」 | 只在工作台保存经确认的字段映射 |
| 通过脚本报告会话和任务变化 | [会话上报协议](SESSION_FEED.md) | 客户端或脚本写入 `data/feeds/`，工作台读取 |
| 让 Agent 领取中枢任务、报告进度、提出记忆建议 | 本机 MCP 服务 | Agent 主动调用工具，Hub 保存变更 |

## 只读查看

MyAgents、DSH、Codex、Claude Code、Gemini CLI 和 OpenCode 已有内置适配器。它们在「接入设置」中默认可见，首次本地识别不需要 MCP，也不会启动客户端。第一次使用可打开一段已知会话，在工作台核对标题、来源与更新时间。新客户端可指定本地文件或目录，在接入助手中试读 JSON、JSONL、标准 SQLite 或 UTF-8 文本。核对标题、编号、状态与所属会话，再保存映射。

把识别出的任务关联到中枢任务后，后续查询和交接可以沿关联返回源记录。字段不全、同名会话或客户端格式变更时，先核对任务详情里的依据。详见[读取范围、映射和原会话定位](DESKTOP.md)。

## 连接 MCP

1. 启动 Trellis。正式地址默认为 `http://127.0.0.1:17873/mcp`，演示地址为 `http://127.0.0.1:17874/mcp`。协议为 Streamable HTTP。无需 MCP 时可以跳过以下全部步骤。
2. 正式版在「接入设置」选择对应来源的「接入说明」，点「复制私密 MCP 配置」。复制操作会使用系统剪贴板，请注意剪贴板历史和跨设备同步。配置只用于选定的客户端。若后台仍是旧版 Hub，请先重新启动配套的新版 Hub。
3. 也可使用 Windows 经典版。在解压目录运行 `.\hub-ui.exe --page agents`。如果当前运行的是演示版，改用 `.\hub-ui.exe --hub http://127.0.0.1:17874 --page agents`。源码开发时可使用 `.\run.ps1 -Classic -Page agents`，演示模式另加 `-Demo`。
   在经典版「Agent」中找到相应客户端，点「查看接入配置」。按该客户端显示的格式填写端点和请求头。每个来源都有自己的令牌，请分开保管。
4. 保存前备份客户端设置，保留其他已启用的 MCP 服务。重新载入客户端配置或启动新会话。先让 Agent 调用 `get_context`，核对结果与当前工作区是否一致。只有在你准备好让该 Agent 上报任务时才允许写入。

| 客户端 | 如何应用工作台生成的配置 |
| --- | --- |
| MyAgents | 在 MCP 工具设置里添加 HTTP 服务，核对 URL 和请求头。把服务同时加入全局可用列表与目标 Agent 的工具列表。 |
| DeepSeek Harness | 按配置页说明，将显示的两个文件保存到独立的本地目录，通过客户端的插件管理启用。 |
| Codex | 将配置片段合并到本机 MCP 配置，已有 `[mcp_servers.trellis]` 时请修改该段，避免重复。使用客户端提供的审批设置。 |
| [Claude Code](https://code.claude.com/docs/en/mcp) | 在用户级 `~/.claude.json` 的 `mcpServers` 下合并 `trellis`，使用 HTTP 传输。在 Claude Code 里用 `/mcp` 检查。 |
| [Gemini CLI](https://geminicli.com/docs/tools/mcp-server/) | 合并到 `~/.gemini/settings.json` 的 `mcpServers`。使用 `httpUrl` 连接本机服务。 |
| [OpenCode](https://opencode.ai/docs/mcp-servers/) | 合并到 `~/.config/opencode/opencode.json` 的 `mcp`，保留 `type` 为 `remote` 和专用请求头。 |

客户端版本不同，入口可能变化。生成的片段可能含完整的 `Authorization` 请求头。**不要把配置片段、令牌或截图贴到 Issue、公开仓库或聊天里。** 本机 Hub 的管理接口面向同一台受信任电脑上的程序，请勿将其转发到公网或局域网。

## 从任务到交接

1. 先调用 `get_context` 查看工作区，或使用交接工单中的 `get_resume_packet` 核对任务、依赖与下一步。
2. 确认由当前 Agent 接手后调用 `claim_task`。有明确进展、遇到阻塞或本轮结束时调用 `report_progress`，附上摘要、下一步和必要依据。
3. 交还任务可用 `release_task`。报告 `done` 后进入待验收，最终完成由用户确认。
4. 新工作用 `propose_task` 提议。长期决定可通过 `submit_memory` 提交，等待核对。查询已有记录使用 `memory_search` 和 `memory_read`。

## 排查连接

- 无法连接时，先确认 Hub 和客户端使用相同的模式及端口。可在本机执行 `Invoke-RestMethod http://127.0.0.1:17873/api/health` 查看正式服务是否就绪。使用自定义端口时同步调整地址。
- 认证失败时，从当前 Hub 的配置页重新核对客户端与令牌。演示库、正式库和不同数据目录之间不要混用配置。
- 只看到历史会话但没有中枢任务时，核对是否已采纳或关联任务。只读识别和主动上报彼此独立。
- 开发者可用 `python scripts/smoke_mcp.py --bin-dir Trellis` 在临时演示库中验证协议，无需操作个人工作区。
