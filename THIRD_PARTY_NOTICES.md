# 第三方组件

Trellis 的[项目许可证](LICENSE)适用于本项目的原创部分。第三方组件遵循各自的许可条款。请在转发 Windows 或 macOS 发布包时保留 `THIRD_PARTY_LICENSES.txt` 和随包提供的其他许可文件。

| 组件 | 说明 |
| --- | --- |
| Rust 桌面端和本地 Hub | [Cargo.lock](Cargo.lock) 锁定版本。按目标平台收集 `trellis`、`hubd` 的普通依赖及构建依赖。Windows 清单另含经典界面 `hub-ui`。 |
| macOS | `objc2` 和 `dispatch` 的 MIT 许可随清单提供。`option-ext` 采用 MPL-2.0，清单附有完整条款和[未修改的源代码下载地址](https://crates.io/api/v1/crates/option-ext/0.2.0/download)。 |
| 经典界面字体 | `epaint_default_fonts` 附带的 Hack、Ubuntu、Noto Emoji 与图标字体声明随清单提供。中文字体从本机系统加载，发布包不包含这些系统字体。 |
| React、Lucide、Markdown 等 | [package-lock.json](crates/desk/web/package-lock.json) 锁定版本。清单包括生产依赖及 Vite 注入页面的辅助代码。Lucide 的声明包含源自 Feather 的图标许可。 |
| SQLite | 随 `libsqlite3-sys` 编译，清单保留了 SQLite 源文件声明。 |
| WebView2 | [Rust 绑定](https://github.com/wravery/webview2-rs) 使用 MIT 许可。微软的 `WebView2Loader.dll` 适用 [Microsoft.Web.WebView2 1.0.3800.47 许可条款](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47/License)，见压缩包中的 `Microsoft-WebView2-LICENSE.txt` 和 `Microsoft-WebView2-NOTICE.txt`。[WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) 由系统单独安装。 |

## 客户端标识

[内置客户端图标](crates/desk/agents/)只用于标识对应的接入来源。MyAgents、DeepSeek Harness 和 OpenAI Codex 使用各自桌面程序随附的应用图标。其余图标分别取自 [Claude 官网](https://claude.com/icon.png)、[Gemini CLI 品牌资源](https://geminicli.com/brand-kit/) 与 [OpenCode 品牌资源](https://opencode.ai/brand)。标识及商标归各自权利人所有，使用这些标识不代表官方背书。工作台运行时只从本机加载图标。

## 生成发布清单

在完成桌面端构建、Cargo 包与 npm 依赖均已就绪的源码目录中运行以下命令。脚本使用 Python 3.10 或更新版本的标准库，离线读取依赖自带的声明。使用 MSVC 构建时把目标改成 `x86_64-pc-windows-msvc`。

```powershell
python scripts/third_party.py --target x86_64-pc-windows-gnullvm
```

macOS 的 Apple Silicon 和 Intel 版本分别使用以下目标。每个发布包保留与其目标一致的清单。

```sh
python3 scripts/third_party.py --target aarch64-apple-darwin
python3 scripts/third_party.py --target x86_64-apple-darwin
```

输出文件默认为 `.tools/public-notices/THIRD_PARTY_LICENSES.txt`，可用 `--output` 自定义。许可允许任选时优先采用 MIT，要求同时遵守的条款一并保留。清单也涵盖部分仅参与构建的组件。升级依赖后应重新生成并核对许可文本。
