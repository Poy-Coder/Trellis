# 从源码构建 Trellis

使用稳定版 Rust 和 Cargo，在仓库根目录执行。桌面程序、Hub、Windows 安装器和打包工具均由 Cargo 构建。运行时使用操作系统的 SQLite（3.38 或更新，需 JSON 支持）和图形接口。桌面版号以 [trellis 包](../crates/desk/Cargo.toml)为准。

[Inter 和 Noto Sans SC](../crates/desk/fonts/README.md) 随源码提供，编译时直接嵌入桌面程序。运行时无需下载或安装字体。打包时会把两份字体许可写入 `THIRD_PARTY_LICENSES.txt`。

## 在 Windows 上构建

使用 x64 Windows。先安装系统更新、Rust 稳定工具链和对应的链接工具。常规 MSVC 环境使用 Visual Studio C++ Build Tools 与 Windows SDK。也可使用已配置链接器的 `x86_64-pc-windows-gnullvm` 工具链。

```powershell
.\scripts\build-desk.ps1
.\run.ps1 -Demo
```

只想试用当前分支时，单独运行 `.\run.ps1 -Demo` 即可。它用 Cargo 检查源码和构建产物，在 `target\v2-demo\` 启动配套程序。如果设置了 `CARGO_TARGET_DIR`，演示目录随之调整。已有的桌面实例请先从托盘退出。

`scripts\build-desk.ps1` 用于更新源码目录的正式工作台，将 `Trellis.exe` 和 `hubd.exe` 放到仓库的 `Trellis\`，写入源码启动标识。可用 `-OutputDirectory` 指定空闲的其他目录。重新构建前请退出该目录中的工作台和 Hub。直接启动源码目录下 `Trellis\Trellis.exe` 使用仓库根目录的 `data\`。便携包默认使用程序旁边的 `data\`。

可选缓存设置 `.tools\build-cache.txt` 只含一行，填写仓库外已存在的绝对路径。构建脚本临时使用该路径下的 `cargo` 和 `Temp`，结束后恢复原环境。

## 在 macOS 上构建

在 macOS 14 或更新版本安装 Xcode Command Line Tools 和匹配本机架构的 Rust。Apple 芯片使用 `aarch64-apple-darwin`，Intel 使用 `x86_64-apple-darwin`。

```sh
bash scripts/build-macos.sh --test
```

脚本先获取锁定的依赖，再离线测试和打包。输出在 `target/macos/`。使用新的输出目录或先把之前的产物移走。打包器用系统工具检查架构和动态链接，生成图标、本地签名及 ZIP。带 `--test` 时会在隔离目录中启动打包后的工作台和演示 Hub，检查数据库和单实例唤回。发行包没有 Apple 公证。

## 修改与调试

```text
cargo run --release --locked -p xtask -- build target/local
cargo run --release --locked -p xtask -- test
cargo run --release --locked -p xtask -- notices
```

- `build` 读取 Cargo 产物路径，成套复制桌面端和 Hub。用 `Trellis --demo` 打开演示工作区。先退出已运行的桌面实例。
- `test` 运行默认工作区测试和独立的原生桌面端到端用例。需要真实数据的回放不会自动执行，详见[回放条件](RUST_MIGRATION.md#验证)。
- `notices` 离线检查当前目标依赖的许可文本。可追加目标三元组，需要预先取得对应的 Cargo 源码包。

## 验证构建

客户端适配测试使用临时目录和虚构记录。修改来源时要覆盖目录不存在、格式变化、读取受限、无会话以及正常读取。检查文件读取前后的数据库与辅助文件，并保持令牌、工作记录和项目路径不进入测试日志或发布包。

## 生成 Windows 安装包与便携包

`xtask dist` 为分发程序单独映射编译路径，避免把开发者的个人目录、源码路径和构建目录写入发行文件。可用 `python scripts/smoke_setup.py --folder <打包目录>` 独立核对压缩包、安装器载荷、私有路径及隔离目录内的安装、回滚和卸载。追加 `--previous <旧版便携包路径>` 可以验证从指定旧包升级及清理。

```powershell
cargo run --release --locked -p xtask -- dist "target\windows-release"
```

每次使用新的输出位置。目录内含便携 ZIP、安装包和用于核对的 `bin\`。打包会检查清单、内嵌归档和安装器自检。便携版请完整解压。维护参数见[安装与升级](DESKTOP.md#安装与升级)。

如需复核发布脚本，可使用 Python 3.11 或更新版本的标准库。以下脚本仅供维护和验证，不随应用分发。

```powershell
python -X utf8 -m unittest discover -s scripts -p "test_*.py"
python -X utf8 scripts/smoke_mcp.py --bin-dir target\windows-release\bin --all-clients
python -X utf8 scripts/smoke_setup.py --folder target\windows-release
```

`smoke_setup.py` 可追加 `--previous` 和一组先前的官方 ZIP，验证原地升级、事务失败恢复和数据保留。

## 从 Windows 发布桌面版

维护者使用 Git、GitHub CLI、curl 和 Python 协调跨平台发布。仓库所有者明确要求发布本人维护的改动时，核对当前账号、远端和分支，在现有权限允许时从 `main` 直接发布，无需另开 PR。其他贡献按[贡献指南](../CONTRIBUTING.md)提交。保留仓库保护规则。

检查版本、分支、差异、更新说明和隐私扫描结果。以下命令默认只预览，正式包须通过 Windows 和两种 Mac 架构的测试。

```powershell
python -X utf8 scripts/release.py 0.19.0 -m "本次更新说明"
python -X utf8 scripts/release.py --verify
```

将示例版号替换为目标版本。`--candidate` 会提交并验证 Windows 候选包，`--publish` 会提交、推送和正式发布。只有完成授权与核对后才执行发布操作。`--verify` 单独从公开下载地址核验指定版号或当前版。构建和下载产物保存在 `target/releases/`，本机交付记录在 `data/release-evidence.json`。

桌面优先请求 [官网最新版清单](https://zft.qixingzhuhsou.top/downloads/latest/SHA256SUMS.txt)，仅允许 HTTPS，每次最多 20 秒、两次重定向和 16 KiB。网络错误、非 200 或解析失败时自动回退到 [GitHub 最新正式版校验清单](https://github.com/Poy-Coder/Trellis/releases/latest/download/SHA256SUMS.txt)。保留三段数字版本、现有文件名和双空格分隔格式。先将四个包和清单放到 `/downloads/v<版本>/`，逐项核对下载和 SHA-256，最后原子切换 `/downloads/latest/SHA256SUMS.txt`，使用短缓存或 `no-cache`。包优先从官网获取，失败时回退 GitHub 同版附件，执行前校验 64 位十六进制摘要。请保留 Windows 安装器的 `--update <绝对目录>` 入口，旧工作台通过它启动新安装器并显示升级确认。官网同步后可运行以下测试，只下载并核对当前平台的发布包。

```powershell
cargo test --release --locked -p trellis update::tests::live_release -- --ignored
```

受保护主分支的项目也可以显式追加 `--release-branch release/v<版本>-<名称>`。此模式只接受已提交、版本一致、工作区干净的发行分支，不向 `main` 写入。先推送发行分支并对同一提交手动触发 `macos.yml`。正式发布会检查 `origin/main` 祖先关系、远端主分支和发行分支的提交、工作流分支、事件与产物摘要。任一分支在发布期间变化都需要重新核对。主分支合并另走仓库审查流程。

## 常见问题

- 缺少 SQLite 函数时检查系统更新，避免向程序目录复制来源不明的 DLL。
- 工作台无法连接时确认对应的 Hub 与工作台同版、端口一致，且数据目录可写。
- 老版本工作台仍在后台时，第二次启动只会唤回已有窗口。先退出旧实例再测试。
