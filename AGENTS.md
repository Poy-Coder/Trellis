# Trellis v2.0.0 · 给 Agent 的工作约定

Trellis 汇集跨设备的 AI 工作历程、经验和记忆，帮助用户清理工作现场。数据存在用户本机与私有 Git 仓库，语义环节按需调用自选模型。

## 产品边界

- 原生桌面使用 Rust、eframe 与 egui。顶部只保留「历程与总结」「经验与记忆」「大扫除」，右上角为「设置」。列表优先展示问题、结论与来源，细节按需展开。
- Vault 中的 Markdown 与设备记录是依据，SQLite 索引可以重建。保留各端独立的设备标识。采集只读访问客户端，禁止改写第三方私有记忆。项目档案仅记录非敏感运维信息和凭据位置。
- 汇聚、比对和基础总结在本机执行。语义处理先压缩、脱敏并预览，用户确认目标和范围后才发送给已授权模型。模型建议不授予操作权限。
- Git 同步仅面向用户指定的私有仓库。遇到冲突列出文件、保留本机提交，禁止强推或静默覆盖。隔离箱、配置备份、令牌和模型凭据留在本机。

## MCP 协作

接入地址和独立 Bearer 配置在「设置 → 本机 MCP」管理。握手读取 `me.md`。使用 `get_briefing` 核对偏好、已验证经验与清理告知。按需调用 `search_work_history`、`search_experiences` 和 `read_experience` 复核原始依据。会话标题用于定位，按正文核实适用范围和用户的最新要求。区分用户确认、执行结果与推测。

通过 `propose_experience` 提交脱敏草稿，写清场景、验证方法和例外，交给用户确认。无主项可由用户直接清理。有主项同时提供用户直接清理和派回原 Agent 核对两个选项。只按清单核实指定目标，核对路径、版本和归属，保留可恢复的原件。MCP 配置先备份再移除指定服务。用 `ack_cleanup_notice` 如实回报，区分已获知与实际处理结果。闭源端通过复制告知。

## 交付

运行 `cargo test --workspace` 和 `cargo build --release`。Windows 使用 `python scripts/smoke_mcp.py --bin-dir <含配套 hubd.exe 的目录> --all-clients` 验证接入。界面修改后启动 `--demo`，逐页核对浅色、深色、最小窗口和滚动。用 `cargo run --release --locked -p xtask -- dist <新目录>` 验证打包。

仅在仓库所有者明确要求发布自己维护的改动时，按[主分支发布流程](docs/BUILD.md#从-windows-发布桌面版)测试并直接发布，无需另开 PR。

[试用](README.md#下载与试用) · [接入与同步](README.md#跨设备迁移与同步) · [引擎验证](crates/local/tests/engines.rs)
