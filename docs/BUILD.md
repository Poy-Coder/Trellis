# 构建 Trellis

当前源码配套构建桌面端 `trellis` 和本机服务 `hubd`，二者共用 `trellis-local`。升级时请一起替换。仓库里的 `crates/hub-ui` 是早期界面，不在默认构建和发行包内，无法连接采用新认证方式的 Hub。

Windows 也可以单独构建 [Rust 原生预览版](RUST_MIGRATION.md)。下文的正式版流程继续保留。

## 在 macOS 上构建

面向 macOS 14 及以上版本。在 Apple 芯片或 Intel Mac 上使用对应架构的稳定版 Rust、Node.js 24、Python 3.11 及以上、Xcode Command Line Tools 和系统的 WKWebView。切换架构时请使用对应的原生终端和 Rust 工具链。

```sh
bash scripts/build-macos.sh --test
```

脚本从锁文件安装前端依赖，编译内嵌资源、桌面程序和 Hub，运行单元测试，复制应用图标并生成第三方许可，用本地签名打包并在临时用户目录测试演示服务。输出文件在 `target/macos/`。如只需打包，省略 `--test`。生成的应用未使用 Developer ID 证书，未经 Apple 公证。

[macOS 构建流程](../.github/workflows/macos.yml) 在 Apple 芯片和 Intel 两类 Mac 上分别构建。自动测试会在原生启动后再次运行同一个应用，验证单实例唤回。发布前还应手动检查程序坞恢复、编辑菜单、钥匙串权限、访达定位和第三方客户端跳转。

## 在 Windows 上构建

以下命令在仓库根目录的 PowerShell 里执行。要了解桌面功能和接入方式，请看[使用说明](DESKTOP.md)。

## 准备环境

建议在 Windows 10 或 11 x64 上使用以下工具。

| 用途 | 工具 |
| --- | --- |
| Rust 编译和链接 | Rustup、当前稳定版 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio Build Tools 的「使用 C++ 的桌面开发」工作负载，包含 MSVC x64 编译器和 Windows SDK |
| 前端构建和测试 | Node.js 24 和随附的 npm。部分单元测试直接导入 TypeScript 文件，建议使用同一 Node.js 主版本 |
| 启动桌面窗口 | Microsoft Edge WebView2 Runtime x64 |
| 可选的自动化测试 | Python 3.12，界面测试另需 Playwright 和本机 Microsoft Edge 浏览器 |

Trellis 使用 Rust 2021、winit、wry、React 19 和 TypeScript。SQLite 通过 `rusqlite` 的 `bundled` 功能编译，无需自行安装数据库服务。Rust 和前端依赖分别由 `Cargo.lock` 和 `crates/desk/web/package-lock.json` 锁定。首次构建需要下载依赖。

如需减少系统盘占用，可以在其他盘创建一个当前用户可写的专用目录，放在仓库外。将其绝对路径写入本机的 `.tools/build-cache.txt`，只写一行，不加引号。`scripts/build-desk.ps1` 和 `scripts/release.py` 会把构建及相关测试的临时文件和 Cargo、npm、Zig、pip 缓存放到该目录，不会修改系统环境变量。首次切换可能需要重新下载依赖。删除这个配置文件即可恢复默认设置。

## 第一次构建

如果当前 Rust 工具链已是 x64 MSVC，可跳过下面前两行。目录覆盖仅影响当前仓库及其子目录。

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
rustup override set stable-x86_64-pc-windows-msvc
rustc -vV
node --version
npm.cmd --version
.\scripts\build-desk.ps1 -RebuildWeb
.\run.ps1 -Demo
```

核对 `rustc -vV` 的 `host` 行。脚本先用 `npm ci` 安装锁定依赖，再执行 `tsc --noEmit` 和 Vite 构建，最后用 Cargo 的 release 配置编译桌面程序与 Hub。首次启动演示模式时，工作台会启动或复用本机演示 Hub。

默认输出目录为 `Trellis\`。以下三个文件要放在同一可写目录中。运行桌面版无需安装 Node.js、Rust 或 Python。

| 文件 | 作用 |
| --- | --- |
| `Trellis.exe` | 内嵌网页资源的桌面程序 |
| `hubd.exe` | 本机 Hub 服务 |
| `WebView2Loader.dll` | 加载系统中的 WebView2 Runtime |

可以用 `.\scripts\build-desk.ps1 -OutputDirectory .\target\portable` 输出到单独的目录。相对路径以仓库根目录为准。`.\run.ps1` 默认启动 `Trellis\` 下的程序，使用自定义目录时请从该目录直接运行 `Trellis.exe --demo`。

项目已有的 x64 GNU LLVM 开发环境也可使用打包脚本。脚本从 Cargo 的构建消息读取程序和 DLL 的实际位置，支持自定义 `CARGO_TARGET_DIR`。自行选择 `x86_64-pc-windows-gnullvm` 时还要提供兼容的 C 编译器、归档工具、链接器和 Windows 导入库。新环境建议采用上面的 MSVC 流程。

## 修改与调试

- **只改 Rust** 时，重新执行 `.\scripts\build-desk.ps1`。缺少前端产物时脚本会自动构建。
- **改动前端** 后，执行 `.\scripts\build-desk.ps1 -RebuildWeb`。依赖未变时也可以在 `crates/desk/web` 中先执行 `npm.cmd run build`，再回到仓库根目录运行打包脚本。Rust 编译时会嵌入 `dist` 文件，单独刷新页面无法更新已编译的程序。

内置客户端编号、名称、别名、图标和 MCP 支持情况由 `crates/local/clients.json` 统一维护，修改后同步构建前端、桌面端和 Hub。客户端主目录解析放在 `crates/local/src/client_paths.rs`。独立使用的上报脚本通过 `scripts/test_trellis_feed.py` 核对保留编号。

默认的桌面演示模式使用端口 `17874`，正式模式使用 `17873`。在仓库内启动，演示模式使用 `data/demo.db`、`data/desk-demo.db` 和 `data/demo-feeds/`。正式模式使用独立的数据库和上报目录。切换模式前先从系统托盘退出工作台，否则新启动只会唤回已有窗口。托盘退出后，Hub 可以继续运行。

### 在浏览器里检查界面

下面的示例只使用 `target/preview-data/` 下的演示数据。请选用两个空闲端口，在一个 PowerShell 窗口里启动前台 Hub，保持它运行。

```powershell
.\Trellis\hubd.exe --demo --port 18774 --data-dir .\target\preview-data
```

在另一个 PowerShell 窗口启动演示预览，访问 [http://127.0.0.1:18775/](http://127.0.0.1:18775/)。预览会连接上一步的演示 Hub。仅在本机调试时使用该入口，请勿将端口转发到公网。

```powershell
$preview = Start-Process -FilePath .\Trellis\Trellis.exe -WindowStyle Hidden -PassThru `
  -WorkingDirectory $PWD.Path -ArgumentList '--demo --port 18774 --preview 18775 --data-dir .\target\preview-data'
```

完成后，在第二个窗口运行 `$preview | Stop-Process` 结束本次预览，在第一个窗口按 `Ctrl+C` 结束演示 Hub。

## 验证构建

请先完成一次前端与桌面打包。Rust 测试会编译包含嵌入资源的桌面程序。Windows 和 macOS 的发布脚本统一执行 `cargo test --locked --release`，由根目录 `Cargo.toml` 的 `default-members` 指定测试范围。

```powershell
cargo test --locked
node --test "crates/desk/web/tests/*.test.mjs"
python -X utf8 -m unittest discover -s scripts -p "test_*.py"
python -X utf8 scripts/smoke_mcp.py --bin-dir Trellis --all-clients
python -X utf8 scripts/smoke_upgrade.py --bin-dir Trellis
```

MCP 测试只启动临时演示 Hub，不接受外部服务地址。`--all-clients` 按内置名单逐个验证接入配置、协议协商、授权、认领、进度、提议、记忆和交接，并确认纯本地客户端无法签发 MCP 配置。省略时只测 Codex。升级测试核对身份不匹配时拒绝连接，配套服务可正常复用。共享库 `trellis-local` 的测试包含本机通信、数据库迁移、只读访问和内容过滤。

如需运行界面测试，可在已安装 Microsoft Edge 的环境中执行以下命令。测试使用无头 Edge、自建的临时演示目录和本机服务，无需真实 Agent 或模型密钥。

```powershell
python -m pip install playwright==1.59.0
python -X utf8 scripts/smoke_desk.py --bin-dir Trellis
python -X utf8 scripts/smoke_codex.py --bin-dir Trellis
python -X utf8 scripts/smoke_clients.py --bin-dir Trellis
python -X utf8 scripts/smoke_office.py --bin-dir Trellis
python -X utf8 scripts/smoke_upkeep.py --bin-dir Trellis
python -X utf8 scripts/smoke_manager.py --bin-dir Trellis
python -X utf8 scripts/smoke_focus.py --bin-dir Trellis
python -X utf8 scripts/smoke_projects.py --bin-dir Trellis
python -X utf8 scripts/smoke_capabilities.py --bin-dir Trellis
python -X utf8 scripts/smoke_work_methods.py --bin-dir Trellis
python -X utf8 scripts/smoke_versions.py --bin-dir Trellis
python -X utf8 scripts/smoke_delegation.py --bin-dir Trellis
python -X utf8 scripts/smoke_windows.py --bin-dir Trellis
```

Windows 上可以用 `python -X utf8 scripts/preview_methods.py --bin-dir Trellis` 在临时演示库试用[工作方法](AGENT_CAPABILITIES.md#工作方法实验)。两项示例任务已经验收，第三项交给另一客户端。先在终端按回车看接续结果，在页面确认共享后再按回车比较。输入 `q` 结束并清理。追加 `--check` 只运行隔离协议检查。

运行 `python -X utf8 scripts/preview_versions.py --bin-dir Trellis` 可在临时演示库试用[文档版本](DESKTOP.md#核对文档版本)与工作方法。按回车结束。演示仅使用临时样本，不接入真实 Agent。安装了 `python-docx`、`python-pptx` 和 `openpyxl` 时，脚本会生成完整的 Office 示例，否则使用最小测试组件。追加 `--check` 只核对演示环境。

桌面界面和中英文 README 共用 `crates/desk/icon.png`。Windows 构建用它生成九档图标中的大尺寸，32 像素及以下使用 `icon-small.png`，安装程序从桌面程序提取图标。macOS 构建将同目录的 `Trellis.icns` 复制到应用资源目录。更新图标时请同步同名 SVG 源文件和导出文件，macOS 使用 `icon-macos.svg` 与 `icon-macos-small.svg`。

MSVC 和 GNU LLVM 链接器直接使用生成的 `.res`，使用传统 MinGW 时需要 `windres`。Windows 专项测试检查图标提取、临时 Hub 被强制结束后的记录、首次快捷方式选项和预览隔离。Rust 测试在临时目录中创建和读回原生快捷方式。

界面测试覆盖任务、会话、交接、日常办公、长期维护、管理助手、专注切换和提醒。运行 `python -X utf8 scripts/preview_focus.py --bin-dir Trellis` 可在浏览器中[试用专注工作流](FOCUS.md)，按回车清理临时演示目录。在真实桌面上仍需单独检查系统托盘、单实例唤回、资源管理器定位和第三方 Agent 跳转。

如需核对本机安装的工作客户端，可显式执行 `cargo test --locked -p trellis local_office_counts -- --ignored --nocapture`。这项诊断只读访问当前用户的本机工作记录，打印会话、请求、清单、记忆、近期文件引用的数量和扫描耗时。默认测试不会执行。WorkBuddy 的 MCP 流程可在隔离演示库用 `python scripts/smoke_mcp.py --bin-dir Trellis --agent workbuddy` 验证。

### 安全与存储回归检查

下表沿用 [v0.13.0 评测](https://niuxue.org/review/trellis-v0.13.0/) 的编号，便于对照当前源码和上面的测试。Windows 测试使用临时数据库、本机模拟服务和合成会话。请勿将真实数据目录或模型凭据用作测试样本。

| 编号 | 验证重点 | 相关测试 |
| --- | --- | --- |
| 1、3、4 | Hub 按配置、地址和凭据版本检查授权，撤销后停止调用。任务更改需有用户确认记录。 | Hub 的 `profiles`、`manager`、`db` 模块和 `smoke_manager.py` |
| 2、10 | 校验来源和本机身份。派单、退回和验收受桌面端授权约束。回报关联本次认领，普通状态中不能出现认领编号。 | `gateway`、`capability_orders`、`smoke_upgrade.py`、`smoke_mcp.py` |
| 5、7 | 记忆包限制目录与大小。升级合并连续重复记录，保留跨项目记录、改回旧内容的历史和最新版本。 | `memory_io`、`memory_pool`、`memory_policy`、`smoke_clients.py`、`smoke_capabilities.py` |
| 6 | 令牌轮换与吊销、单项授权、释放后的权限变化、分来源记忆读取。 | `db` 和 `smoke_mcp.py` 的多种 Agent 身份 |
| 8、9 | 缓存失效、只读打开源数据库、读取失败后恢复、敏感内容过滤、响应大小限制及数据库迁移。 | `trellis-local`、`file_cache`、`model`、`smoke_clients.py`、`smoke_capabilities.py` |
| 11、12 | 历史索引受条数、字节和期限限制。验证连续大段追加能够续读，单个异常来源不会触发整库反复重扫。 | 桌面端的 `review` 模块和 `smoke_capabilities.py` |
| 13 | 文件名规则一致、退回意见边界、队列分页、决定保留期和旧标识兼容。 | `decisions`、`capability_orders`、`identity`、`smoke_delegation.py` |

安装后的权限与数据保留范围见[数据与安全](../SECURITY.md)。上述回归测试没有使用在线模型，也不衡量真实机器的磁盘吞吐量。

## 生成 Windows 安装包与便携包

安装程序使用 Windows 自带的 .NET Framework x64 编译器 `%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe`，用户无需安装开发工具。正式构建请使用下方的发布脚本，它会把本机项目和用户路径从构建产物中移除。需要单独打包验证时，可在已经产出发布级二进制文件后运行以下命令。

```powershell
python -X utf8 scripts/package_windows.py --bin-dir target/windows/bin --output-dir target/windows
$version = python -X utf8 -c "from scripts.package_windows import desktop_version; print(desktop_version())"
python -X utf8 scripts/package_setup.py --archive "target/windows/Trellis-v$version-windows-x64.zip"
python -X utf8 scripts/smoke_setup.py --folder target/windows --hub target/windows/bin/hubd.exe
```

安装器嵌入同版 ZIP 和摘要，启动时检查资源，`--verify` 只校验并退出。测试在临时目录中准备数据和快捷方式，模拟旧版、占用、取消、意外中断、恢复、重复安装和多实例。需要测试真实旧版时，给 `smoke_setup.py` 追加 `--previous` 和已核对来源及摘要的旧版 Windows ZIP 路径。测试会校验旧包结构，再运行其中的演示 Hub。请勿使用不受信任的包。

## 从 Windows 发布桌面版

维护者在本机 `main` 分支双击仓库根目录的 [release.cmd](../release.cmd)，输入新版本号和更新说明。核对待推送的提交、文件和发行说明后输入 `Y`。窗口需要保持打开，直到出现「公开下载验证通过」。其他输入将取消发布。

命令行也可使用 [scripts/release.py](../scripts/release.py)。以下版本号和说明仅供示例。默认只预览，加入 `--publish` 就会执行，无需再次确认。多条更新说明可重复使用 `-m`。

```powershell
python -X utf8 scripts/release.py 0.11.0 -m "优化看板筛选"
python -X utf8 scripts/release.py 0.11.0 -m "优化看板筛选" --publish
```

要在推送前长时间试运行，可先把 `--publish` 换成 `--candidate`。这会在本地更新版本、创建提交、运行测试并生成 Windows 包，停在推送之前。验证后在工作区没有新改动时运行 `python -X utf8 scripts/release.py 0.11.0 --publish`，换成对应版本号即可。脚本会核对提交、压缩包摘要与二进制内容，复用已通过测试的候选包。

首次使用需要上文的 Windows 构建工具、Python 3.12、Playwright、Edge、Git、curl 和已登录 GitHub 的 `gh`。本机需有向 `Poy-Coder/Trellis` 的 `main` 推送代码、读取 Actions 构建和发布 Releases 的权限。脚本使用 Git 和 GitHub CLI 已有的登录配置。

1. 脚本会提交已跟踪的改动、暂存区的新增文件、`crates/*` 下源码及测试目录里的新代码和 `scripts/` 下的新脚本。新资源和文档请先单独 `git add`。请在确认时检查是否混入无关改动。未提交的个人配置、数据库和本地安装目录应留在忽略列表里。
2. 脚本更新桌面端和前端版本、锁文件、中英文下载链接和更新记录并创建本地提交。它会重新安装前端依赖、编译 Windows 程序、运行单元测试和十五组隔离测试。输出位于 `target/releases/`，不会替换正在使用的程序。
3. Windows 安装版还会单独执行安装与升级测试。脚本核对安装包中嵌入的 ZIP 是否与便携包逐字节一致，两份文件的摘要都会写入本地构建记录。
4. 本地验证通过后，脚本直接推送到 `main`，等待同一提交的 Apple 芯片和 Intel 构建。安装程序和三个压缩包全部通过检查后才会生成 `SHA256SUMS.txt`，上传五个附件，核对草稿，发布为最新正式版，再从公开链接下载校验。v0.12.0 及以前的版本仍按四个附件核对。

**中断后继续**　若已创建本地发行提交，双击时填相同版本号，或用 `python -X utf8 scripts/release.py 0.11.0 --publish` 重跑。对应提交已测试的 Windows 包可以复用。脚本会核对已有草稿，只补缺失的附件。遇到文件摘要不同、远端分支改变或测试失败时会停止，不会强制推送或覆盖附件。Mac 测试失败可按输出的 Actions 链接查看原因，临时故障可在 GitHub 重跑相应任务。

**只核验公开附件**　运行 `python -X utf8 scripts/release.py 0.10.0 --verify`。这只会读取 GitHub 并下载文件到 `target/releases/`。

## 常见问题

| 现象 | 处理方法 |
| --- | --- |
| 找不到 `link.exe` 或编译 SQLite 失败 | 检查 C++ 工作负载与 Windows SDK，使用 x64 开发者 PowerShell，确认 `rustc -vV` 和本地 Cargo 配置没有指向不同目标 |
| 找不到 `web/dist/app.js`、`index.css` 或 `index.html` | 从根目录重新运行 `.\scripts\build-desk.ps1 -RebuildWeb` |
| 测试提示无法加载 `.ts` 或找不到 `esbuild` | 检查 Node.js 24 是否生效，重新安装锁定的前端依赖 |
| 打包时程序正在使用 | 先从托盘退出，再确认目标目录对应的 Hub 是否仍被其他客户端使用。也可用 `-OutputDirectory` 打包到新目录 |
| 页面未启动或 WebView2 初始化失败 | 检查三个文件是否齐全，确认系统已安装 WebView2 Runtime，程序所在目录可写 |
| 端口冲突 | 使用 `.\run.ps1 -Demo -Port 18774` 指定空闲端口。复用相同模式的已有 Hub 会继续读取该 Hub 的数据库 |
