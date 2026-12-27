<p align="center"><img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/assets/IconDock-logo.png" alt="IconDock" width="140"></p>

# IconDock

[![CI](https://github.com/mengqi1436/IconDock/actions/workflows/ci.yml/badge.svg)](https://github.com/mengqi1436/IconDock/actions/workflows/ci.yml)

Windows 桌面图标收纳工具。把鼠标碰到屏幕顶边中央，或者按 `Ctrl+Alt+Space`，会弹出一个面板，里面是你自己整理的分页图标，点一下就启动程序。桌面可以保持干净。

**IconDock 只做一件事：图标的快速收纳与启动。** 它是一个轻量级的启动工具，不做其他臃肿设计——没有插件系统，不集成全盘搜索，不变成全能启动器，不做遥测。功能边界以「功能全景」一节为准，超出这个范围的建议一律不接受。

IconDock 只保存指向程序的引用，不移动也不删除你的文件。

> 本项目完全由 [DeepSeek](https://www.deepseek.com) 进行开发与设计。

## 下载安装

从 [Releases](https://github.com/mengqi1436/IconDock/releases) 页面下载 `IconDock-Setup-<版本>.exe` 安装包：按当前用户安装，不需要管理员权限，装完自动启动。程序更新同样走安装包，客户端在后台下载新安装包后静默重装，不需要手动操作。

首次启动时，程序在后台扫描开始菜单、桌面上的快捷方式与商店应用建立应用库，面板会自动弹出一次；之后它常驻在后台，不占任务栏按钮，通知区（托盘）里有一个图标，可以在设置里关掉。

## 上手

**唤出面板**——三种方式任选：

1. 鼠标碰到屏幕顶边中央，停约一瞬（200 毫秒）；
2. 按全局热键（默认 `Ctrl+Alt+Space`，可在设置里改）。热键是切换键，面板开着时再按一次就收起；
3. 左键单击托盘图标（托盘图标开着时）。

面板在鼠标所在的屏幕弹出。点面板外面、按 `Esc`、或者启动了条目，面板自动隐藏。

**搜索**——面板打开后直接打字就是搜索，中文支持拼音全拼和首字母，`↑` `↓` 选择、`Enter` 打开。顶部标签栏也有一格常驻搜索栏，点一下就能输入。

**整理分页**——第一项固定是"系统工具"，其余分页自己建：

- 点标签栏的加号新建分页，双击重命名，拖动排序；
- 在分页空白处右键选"添加"，从应用库把程序、文件、文件夹或网址加进当前分页（支持多选）；
- 同一个右键菜单里还能按名称排序、新建分页、退出程序；托盘图标关掉之后，退出就走这里；
- 拖动图标调整顺序，"系统工具"分页里的图标也能拖；同一个程序可以放进多个分页；
- 右键图标可以打开、重命名、换图标、设置以管理员身份运行、移出分页。

## 界面

亮色与深色主题（默认跟随系统）：

<p>
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/panel-user-tab.png" alt="亮色主题下的常用分页" width="49%" align="top">
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/dark.png" alt="深色主题" width="49%" align="top">
</p>

系统工具分页与搜索：

<p>
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/panel-system-tools.png" alt="系统工具分页" width="49%" align="top">
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/search.png" alt="搜索" width="49%" align="top">
</p>

设置气泡与添加窗口：

<p>
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/settings.png" alt="设置" width="49%" align="top">
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/add-window.png" alt="添加到分页" width="49%" align="top">
</p>

条目右键菜单与属性窗口：

<p>
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/context-menu.png" alt="条目的右键菜单" width="49%" align="top">
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/props-window.png" alt="条目属性" width="49%" align="top">
</p>

关机这类动作会先确认：

<p align="center">
  <img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/docs/screenshots/confirm-shutdown.png" alt="关机前确认" width="49%" align="top">
</p>

截图由程序在内存里渲染生成，条目图标是示意，实际显示的是各程序自己的图标。重新生成的命令写在 `crates/icondock-app/src/app/panel_ui/doc_shots.rs` 的文件头。

## 功能

**唤出与常驻**

- 顶边热区、全局热键、托盘左键三种唤出方式；多显示器下跟随鼠标所在屏幕；
- 单实例运行，常驻后台，不占任务栏按钮、不进 Alt+Tab；通知区的托盘图标默认显示，可以在设置里关掉；
- 可选开机自启。

**分页与条目**

- 第一项固定"系统工具"，其余分页自由新建、重命名、排序；
- 收纳对象：开始菜单程序、桌面快捷方式、商店应用、文件、文件夹、网址；
- 同一条目可进多个分页；拖动排序；数据里只存引用，原文件不动。

**每个条目可调**

- 重命名、自定义图标、以管理员身份运行（启动时过 UAC）、启动参数、工作目录。

**系统工具**

- 内置 15 个工具：此电脑、回收站、设置、控制面板、任务管理器、锁定、睡眠、关机、重启、注销、休眠、运行、网络连接、显示桌面、清空回收站；
- 在设置里勾选哪些出现在分页里，新勾选的排在末尾；图标可以拖动排序；关机、重启这类动作先弹确认。

**外观**

- 亮色 / 深色 / 跟随系统；
- 十二套配色，对比度逐套验证；其中八套照搬 [BairesDev AI Colors](https://www.bairesdev.com/tools/ai-colors) 的色值，各有固定的样子；
- 图标四档大小；格子宽度有最小保底，小图标档标签也不会截断。

**自动更新**

- 每 15 分钟检查一次新版本（启动后 1 分钟先查一次）；
- 更新清单带 ed25519 签名校验，后台下载新版本的安装包、验签通过后趁面板隐藏时静默重装，装完自动启动；失败时给出下载页链接。

**可靠性与轻量**

- 软件渲染，不依赖显卡；隐藏时几乎不占 CPU；
- 配置写入用"临时文件再改名"，写坏会自动备份恢复；
- 异常退出后下次启动托盘提示，可打开日志目录。

## 设置

设置在面板右上角的三横线里，分四页：

- **主题**：跟随系统 / 浅色 / 深色；图标大小（四档）；
- **配色**：十二套配色，每张卡是一排五个色点加名字。除了苹果蓝、紫丁香、鼠尾草、琥珀橙，还有照搬 [BairesDev AI Colors](https://www.bairesdev.com/tools/ai-colors) 色值的八套：北欧蓝、海军粉、青碧、秋赭、霓虹、炭橙、深蓝、暗紫。这八套各只有一个样子，色卡上是什么色、面板就是什么色（北欧蓝、海军粉、青碧、秋赭是亮底，其余四套是暗底），不随主题设置变；主题设置只管前四套；
- **通用**：全局热键（点当前的组合键，再按新的；按一次弹出，再按一次收起）、开机自启、托盘图标（默认开；关掉后不显示通知区图标，退出改走面板空白处的右键菜单）、隐藏桌面图标（默认关；开启后退出程序或卸载会自动恢复）；
- **工具**：勾选哪些系统工具显示在"系统工具"分页里（新勾选的排在分页末尾，要调顺序就在分页里拖）。

## 数据与隐私

- 配置在 `%APPDATA%\IconDock\`，图标缓存与日志在 `%LOCALAPPDATA%\IconDock\`；
- 不做遥测；唯一的联网行为是检查更新；
- 卸载不删除你收纳的原始文件——面板里只存过引用。

## 系统要求

Windows 10 22H2 或 Windows 11，64 位。

## 从源码构建

需要 Rust 工具链（`stable-x86_64-pc-windows-msvc`）和 Visual Studio 2022 Build Tools 的 C++ 工具集。仓库里的 `rust-toolchain.toml` 会让 rustup 选用正确的工具链。

```
cargo build --release
```

产物是 `target\release\IconDock.exe`。测试用 `cargo test --workspace`。完整的设计方案与验证记录在 [`docs/`](docs/DESIGN.md)。

## 许可证

Copyright (C) 2026 mengqi1436

以 [GPL-3.0](LICENSE)（GPL-3.0-only）发布：允许自由使用、修改与再分发，但衍生作品必须同样以 GPL-3.0 开源。安装向导第一步也会展示协议全文。

本程序不含任何担保；界面使用 [Slint](https://slint.dev)，按 Slint Royalty-free 2.0 许可使用。

<p align="center"><img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/assets/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" width="140"></p>
