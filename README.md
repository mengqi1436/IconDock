<p align="center"><img src="assets/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" width="180"></p>

# IconDock

Windows 桌面图标收纳工具。把鼠标碰到屏幕顶边中央，或者按 `Ctrl+Alt+Space`，会弹出一个面板，里面是你自己整理的分页图标，点一下就启动程序。桌面可以保持干净。

IconDock 只保存指向程序的引用，不移动也不删除你的文件。

> 本项目完全由 [DeepSeek](https://www.deepseek.com) 进行开发与设计。

## 状态

开发中，尚未发布。完整的设计与验证记录在 [`docs/`](docs/DESIGN.md)。

## 功能

- **唤出面板**：顶边热区、全局热键、托盘左键，三种方式任选。失焦或按 `Esc` 隐藏。
- **分页**：第一项固定是"系统工具"，其余分页自己建、自己排。同一个程序可以放进多个分页。
- **收纳对象**：开始菜单里的程序、商店应用、文件、文件夹、网址。
- **搜索**：面板打开后直接打字。中英文都支持，中文可以用拼音全拼或首字母。
- **每个条目的设置**：重命名、换图标、是否以管理员身份运行、参数、工作目录。
- **轻量**：软件渲染，不依赖显卡；隐藏时几乎不占 CPU；唯一的联网行为是检查更新。
- **安装**：按用户安装，不需要管理员权限。单个 exe。

## 系统要求

Windows 10 22H2 或 Windows 11，64 位。

## 从源码构建

需要 Rust 工具链（`stable-x86_64-pc-windows-msvc`）和 Visual Studio 2022 Build Tools 的 C++ 工具集。仓库里的 `rust-toolchain.toml` 会让 rustup 选用正确的工具链。

```
cargo build --release
```

产物是 `target\release\IconDock.exe`。

## 许可证

Copyright (C) 2026 mengqi1436

以 [GPL-3.0](LICENSE)（GPL-3.0-only）发布：允许自由使用、修改与再分发，但衍生作品必须同样以 GPL-3.0 开源。安装向导第一步也会展示协议全文。

本程序不含任何担保；界面使用 [Slint](https://slint.dev)，按 Slint Royalty-free 2.0 许可使用。

界面使用 [Slint](https://slint.dev)，按 Slint Royalty-free 2.0 许可使用。
