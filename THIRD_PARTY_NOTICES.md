# 第三方组件

Trellis 的[项目许可证](LICENSE)适用于本项目的原创部分。第三方组件遵循各自的许可条款。请在转发 Windows 便携包时保留 `THIRD_PARTY_LICENSES.txt` 和随包提供的其他许可文件。

| 组件 | 说明 |
| --- | --- |
| Rust 桌面端和本地 Hub | [Cargo.lock](Cargo.lock) 锁定版本。发布清单按目标平台收集 `trellis`、`hubd` 和经典界面 `hub-ui` 的普通依赖及构建依赖。 |
| 经典界面字体 | `epaint_default_fonts` 附带的 Hack、Ubuntu、Noto Emoji 与图标字体声明随清单提供。中文字体从本机系统加载，发布包不包含这些系统字体。 |
| React、Lucide、Markdown 等 | [package-lock.json](crates/desk/web/package-lock.json) 锁定版本。清单包括生产依赖及 Vite 注入页面的辅助代码。Lucide 的声明包含源自 Feather 的图标许可。 |
| SQLite | 随 `libsqlite3-sys` 编译，清单保留了 SQLite 源文件声明。 |
| WebView2 | [Rust 绑定](https://github.com/wravery/webview2-rs) 使用 MIT 许可。微软的 `WebView2Loader.dll` 适用 [Microsoft.Web.WebView2 1.0.3800.47 许可条款](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47/License)，见压缩包中的 `Microsoft-WebView2-LICENSE.txt` 和 `Microsoft-WebView2-NOTICE.txt`。[WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) 由系统单独安装。 |

## 生成发布清单

在完成桌面端构建、Cargo 包与 npm 依赖均已就绪的源码目录中运行以下命令。脚本使用 Python 3.10 或更新版本的标准库，离线读取依赖自带的声明。使用 MSVC 构建时把目标改成 `x86_64-pc-windows-msvc`。

```powershell
python scripts/third_party.py --target x86_64-pc-windows-gnullvm
```

输出文件为 `.tools/public-notices/THIRD_PARTY_LICENSES.txt`。许可允许任选时优先采用 MIT，要求同时遵守的条款一并保留。清单也涵盖部分仅参与构建的组件。升级依赖后应重新生成并核对许可文本。
