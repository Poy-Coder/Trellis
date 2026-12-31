<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis"></p>

# Trellis v2

[English](README.en.md) · [构建与打包](docs/BUILD.md)

Trellis 把多台电脑上与不同 AI 合作的记录汇入一个 Markdown Vault，让你找回问题和结论、保存已验证的经验、清理遗留文件和工具。

**数据存在用户本机与私有 Git 仓库，语义环节按需调用自选模型。** 不连接远端时，资料只保存在本机。基础总结、扫描与比对不调用模型。深度年度总结和经验提炼会先展示目标模型与发送内容，确认后才发送。

## 下载与试用

本分支提供 Windows 和 macOS 原生桌面源码。使用 Rust 构建配套的桌面与 Hub，在仓库根目录运行以下命令。

```sh
cargo run --release --locked -p xtask -- build target/v2
```

Windows 运行 `target\v2\Trellis.exe --demo`，macOS 运行 `target/v2/Trellis --demo`。演示使用独立数据库、样例 Vault 与可还原的文件，包含家里电脑和单位工作机。演示不扫描真实客户端，不连远程仓库，不发送模型请求。退出演示后去掉 `--demo` 即可打开正式工作区。

## 四个入口

- **历程与总结**　点击「汇聚本机记录」，按设备和日期筛选，按时间或项目阅读问题、结论与来源。点击会话可定位原端，CLI 会复制恢复命令，异地会话可复制定位信息。生成的 Markdown 存入 `vault/reviews/`，支持直接阅读、编辑和打开。年度总结使用所选区间结束日期所在的全年。
- **经验与记忆**　用 200–300 字的 `me.md` 说明偏好和协作边界。MCP 在握手时读取它，不改写其他客户端的私有记忆。经验提案和模型提炼结果先成为草稿，确认后可检索或导出为 `AGENTS.md`、`CLAUDE.md`、`SKILL.md`。原生记忆只读展示，标注过时引用。项目档案分列运维配置和凭据位置，禁止写入明文密钥。
- **大扫除**　刷新工具清单，选择工作区检查版本、废稿、工作树、依赖和缓存。无主项可直接回收或隔离。有主项可由你确认后直接清，也可派回原 Agent 核对。清单通过 `get_briefing` 送达，或复制到原端。清理后按客户端追踪告知状态。隔离箱可还原原件。MCP 仅移除指定服务，先备份和校验原配置，文件有新修改时拒绝回滚。工作树仅支持隔离。系统回收站项目通过系统还原。
- **设置**　雷达覆盖 MyAgents、DSH、Codex、Claude Code、Gemini CLI、OpenCode、WorkBuddy 和豆包工作，另有[声明式规则](crates/local/agents-registry.json)。可手选数据目录，通用向导将确认后的规则写入 `vault/agents-registry.local.json`。配置模型后单独授权。按客户端签发、复制、轮换或撤销 MCP Bearer 配置，默认地址为 `http://127.0.0.1:17873/mcp`。豆包工作仅支持本机读取。

## 跨设备迁移与同步

1. 在设置查看 Vault 路径。连接前核对会话摘要、记忆、文档和路径信息。仅使用由你控制的私有仓库，切勿公开上传整个数据目录、隔离箱、接入配置或迁移包。
2. 安装 Git 并配置提交身份和凭据。可通过已登录的 gh 创建 GitHub 私有仓，或测试并保存 Git URL，包括 NAS 与自建 Git。点击「立即同步」提交、拉取并推送。离线保留本机提交，冲突会列出文件并停止推送，手动合并后重试。
3. 在另一台设备首次打开前可将同一仓库克隆到该设备的空 Vault 路径。也可导出未加密的 ZIP，在另一台机器导入到新目录。导入不会更换当前库。要切换目录，先退出桌面与 Hub，在数据目录的 `vault-path.txt` 写入目标绝对路径后重新启动。每台机器保留各自的 `device-id`。

## 验证

```sh
cargo test --workspace
cargo build --release
cargo run --release --locked -p xtask -- dist target/v2-dist
python scripts/smoke_mcp.py --bin-dir target/v2-dist/bin --all-clients
```

最后一条适用于 Windows 打包目录。重复打包请指定新的输出目录。[引擎测试](crates/local/tests/engines.rs)覆盖真实临时 Git 仓库、隔离还原和导出边界。
