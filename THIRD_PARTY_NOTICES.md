# 第三方组件

Trellis 的[项目许可证](LICENSE)适用于本项目的原创部分。第三方组件遵循各自的许可条款。请在转发 Windows 或 macOS 发布包时保留 `THIRD_PARTY_LICENSES.txt` 和随包提供的其他许可文件。

| 组件 | 说明 |
| --- | --- |
| 桌面、Hub、安装器与打包工具 | [Cargo.lock](Cargo.lock) 锁定版本。构建时按目标平台收集普通依赖及构建依赖，包括 eframe、egui、winit 和系统接口绑定。 |
| SQLite | 通过 `rusqlite` 调用操作系统提供的 SQLite。Windows 使用 `winsqlite3.dll`，macOS 使用 `libsqlite3`。 |
| 内置字体 | [Inter](crates/desk/fonts/Inter-OFL.txt) 和 [Noto Sans SC](crates/desk/fonts/NotoSansSC-OFL.txt) 采用 SIL Open Font License 1.1。[来源及校验值](crates/desk/fonts/README.md) |
| 系统资源 | 窗口、文件夹选择和图形服务由本机提供。第三方商标归各自权利人所有。 |

## 生成发布清单

在 Cargo 依赖就绪后运行 `cargo run --locked --release -p xtask -- notices`，可选参数为目标三元组。该命令离线核对依赖和许可正文。`xtask dist` 调用同一生成逻辑，将清单写入 Windows 便携包和安装器内容，或写入 Mac 应用包。详见[构建与验证](docs/BUILD.md)。
