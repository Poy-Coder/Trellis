<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis"></p>

# Trellis v2

[English](README.en.md) · [使用与接入](docs/V2.md) · [数据与安全](SECURITY.md) · [构建与打包](docs/BUILD.md)

> 你还记得，和 AI 一起做过多少文件、多少项目、多少产品吗？
> 你们的故事，你还记得多少？
> 交接任务的时候，丢失了多少？浪费了多少 token？
> 当你改了一轮又一轮之后，你真的会去看你最初定下的那个方案文件吗？

Trellis 把多台电脑上与不同 AI 合作的记录汇入一个 Markdown Vault，让你找回问题和结论、保存已验证的经验、清理遗留文件和工具。

**数据默认保存在本机，可同步到自己的私有 Git 仓库。** 扫描、检索、比对、手写经验和基础总结都能离线使用。提炼摘要和经验、深度总结、稿件判断及过时引用核查可选用已授权的模型。每次都会显示目标和实际摘录，确认后才发送。

## 下载与试用

<!-- trellis:downloads:start -->
[Trellis v2.0.1](https://github.com/Poy-Coder/Trellis/releases/tag/v2.0.1) · [更新记录](CHANGELOG.md) · [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/SHA256SUMS.txt)

| 系统 | 下载 |
| --- | --- |
| Windows x64 安装与升级（推荐） | [Trellis-v2.0.1-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-windows-x64-setup.exe) |
| Windows x64 便携版 | [Trellis-v2.0.1-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-windows-x64.zip) |
| macOS 14+ · Apple 芯片 | [Trellis-v2.0.1-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-macos-arm64.zip) |
| macOS 14+ · Intel | [Trellis-v2.0.1-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-macos-x86_64.zip) |
<!-- trellis:downloads:end -->

Windows 可运行安装器，或完整解压便携包后打开 `Trellis.exe`。macOS 请选对应架构，将 `Trellis.app` 拖入「应用程序」。Windows 发行程序未签名，Mac 版使用本地签名，未经 Apple 公证。

**从 v0.22 升级前**，请退出工作台和 Hub，备份并单独保留原数据目录。Windows 安装器可原地升级，校验通过后会清理旧程序、已验证的升级备份和识别出的旧库。便携版请解压到空目录。v2 不导入旧看板。请按[首次配置指引](docs/V2.md#从-v022-升级)重选目录、授权模型并重新签发各端配置。

### 从源码试用

在仓库根目录使用 Rust 构建配套的桌面与 Hub。

```sh
cargo run --release --locked -p xtask -- build target/v2
```

Windows 运行 `target\v2\Trellis.exe --demo`，macOS 运行 `target/v2/Trellis --demo`。演示使用独立数据库、样例 Vault 与可还原的文件，包含家里电脑和单位工作机。演示不扫描真实客户端，不连远程仓库，不发送模型请求。退出演示后去掉 `--demo` 即可打开正式工作区。

Windows 源码用户也可以双击「试用新版.cmd」。脚本用 Cargo 核对源码，在独立的构建目录运行演示，不替换已有安装。已有桌面实例请先从托盘退出。

## 四个入口

- **历程与总结**　扫描本机记录，按设备和日期查看问题、结论与来源。可以点击热力图中的活跃日期，或输入多个关键词找会话。按需跳转原端或复制定位信息。基础总结和深度总结都遵循日期及设备范围，列表搜索不影响总结。选整年可生成年度总结。文稿保存在 `reviews/`。
- **经验与记忆**　用 `me.md` 说明协作偏好。手写、模型提炼和 MCP 提交的经验先进入草稿，确认收录后才能通过 MCP 检索、单独导出或按筛选结果批量导出。查看只读记忆、核对旧引用，编写包含运维配置与凭据位置的项目档案。
- **大扫除**　选择工作区核对废稿、重复文档、工作树与依赖。在「工具与占用」对照各端 Skill、MCP 和本机缓存。无主项可直接清理，有主项也可派回原 Agent 核对。隔离箱支持还原和复核超期项，配置先备份再移除指定服务。告知追踪区分待送达、已获知与实际核对结果。
- **设置**　雷达覆盖 MyAgents、DSH、Codex、Claude Code、Gemini CLI、OpenCode、WorkBuddy 和豆包工作，另有[声明式规则](crates/local/agents-registry.json)。可接入自定义目录、修改本机显示名称、重建索引、切换资料库、管理模型与每端独立的 MCP 凭据。默认 MCP 地址为 `http://127.0.0.1:17873/mcp`，豆包工作仅支持本机读取。

## 跨设备迁移与同步

1. 在设置查看 Vault 路径。连接前核对会话摘要、记忆、文档和路径信息。仅使用由你控制的私有仓库，切勿公开上传整个数据目录、隔离箱、接入配置或迁移包。
2. 安装 Git 并配置提交身份和凭据。可通过已登录的 gh 创建 GitHub 私有仓，或测试并保存 Git URL，包括 NAS 与自建 Git。点击「立即同步」提交、拉取并推送。离线保留本机提交，冲突会列出文件并停止推送，手动合并后重试。
3. 在另一台设备将同一仓库克隆到新目录，或把未加密的 ZIP 导入一个尚不存在的目录。打开「设置 → 切换资料库」，核对路径及条目数量后确认。选择已有的空文件夹会新建独立资料库。导入和切换分开执行，每台机器保留自己的 `device-id`。
4. 如果旧记忆未通过检查，可点「预检脱敏副本」，查看受影响的文件后另存 ZIP。只处理迁移包中的记忆镜像和索引。其他文档如含凭据，需先在本机检查。原库和已有 Git 历史不会被改写。

## 验证

```sh
cargo test --workspace
cargo build --release
cargo run --release --locked -p xtask -- dist target/v2-dist
python scripts/smoke_mcp.py --bin-dir target/v2-dist/bin --all-clients
```

最后一条适用于 Windows 打包目录。重复打包请指定新的输出目录。[引擎测试](crates/local/tests/engines.rs)覆盖真实临时 Git 仓库、隔离还原和导出边界。
