<p align="center"><img src="https://cdn.jsdelivr.net/gh/mengqi1436/IconDock@main/assets/IconDock-logo.png" alt="IconDock" width="140"></p>

# IconDock

[![CI](https://github.com/mengqi1436/IconDock/actions/workflows/ci.yml/badge.svg)](https://github.com/mengqi1436/IconDock/actions/workflows/ci.yml)

**IconDock 是一个轻量级的启动工具，只做图标的快速收纳与启动。**

把常用的程序、文件、文件夹和网址收进一个面板，分页整理。用的时候把鼠标碰到屏幕顶边中央，或按全局热键（默认 `Ctrl+Alt+Space`，可在设置里改成别的组合）唤出，点一下就启动，桌面可以保持干净。面板里的条目只存指向原文件的引用，不移动也不删除任何东西。

> 本项目完全由 [DeepSeek](https://www.deepseek.com) 进行开发与设计。

## 下载安装

从 [Releases](https://github.com/mengqi1436/IconDock/releases) 下载 `IconDock-Setup-<版本>.exe`，双击安装。按当前用户安装，不需要管理员权限；默认优先装到第一个可写的非系统盘（没有可用非系统盘时回退到用户目录），首次安装和升级都能在向导里改安装路径。向导的附加任务里可以勾选是否创建桌面快捷方式、是否开机自启。装完自动启动（完成页可取消）。

首次启动时，程序在后台扫描开始菜单、桌面快捷方式与商店应用，建好应用库后面板自动弹出一次。之后它常驻后台：不占任务栏按钮、不进 Alt+Tab，只在通知区有一个托盘图标。

程序更新同样是静默的：新版本的安装包在后台下载并校验签名，趁面板隐藏时自动重装，配置保留，装完启动新版本。

## 上手

**唤出面板**，三种方式任选：

1. 鼠标碰到屏幕顶边中央，停约一瞬（200 毫秒）；
2. 按全局热键（默认 `Ctrl+Alt+Space`）。它是切换键，面板开着时再按一次就收起；
3. 左键单击托盘图标。

面板在你当前使用的屏幕弹出。点面板外面、按 `Esc`、或者启动了条目，面板自动隐藏。

**添加条目**：在分页空白处右键选「添加」，从应用库里勾选要收进来的程序、文件、文件夹或网址（支持多选）。

**搜索**：面板打开后直接打字就是搜索，中文支持拼音全拼和首字母，`↑` `↓` 选择、`Enter` 打开。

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

### 分页与条目

- 第一项固定是「系统工具」，其余分页自由新建、重命名、拖动排序；
- 可收纳：开始菜单程序、桌面快捷方式、商店应用、文件、文件夹、网址；
- 同一条目可放进多个分页；拖动图标调整顺序；
- 条目右键可以打开、重命名、换图标、移出分页；
- 每个条目可调：自定义图标、以管理员身份运行（启动时过 UAC）、启动参数、工作目录。

### 系统工具

- 内置 15 个：此电脑、回收站、设置、控制面板、任务管理器、锁定、睡眠、关机、重启、注销、休眠、运行、网络连接、显示桌面、清空回收站；
- 在设置里勾选哪些显示出来；关机、重启这类动作先弹确认。

### 外观

- 亮色 / 深色 / 跟随系统；
- 十二套配色，对比度逐套验证；其中八套照搬 [BairesDev AI Colors](https://www.bairesdev.com/tools/ai-colors) 的色值，各有固定的样子；
- 图标四档大小，小图标档标签也不截断。

### 常驻与可靠

- 单实例运行；可选开机自启；
- 软件渲染，不依赖显卡；隐藏时几乎不占 CPU；
- 配置写入用「临时文件再改名」，写坏会自动备份恢复；
- 异常退出后下次启动托盘提示，可打开日志目录。

## 设置

设置在面板右上角的三横线里，分四页：

| 页 | 管什么 |
|---|---|
| 主题 | 跟随系统 / 浅色 / 深色；图标大小 |
| 配色 | 十二套配色，点卡片即切换 |
| 通用 | 全局热键、开机自启、托盘图标、隐藏桌面图标 |
| 工具 | 勾选哪些系统工具显示出来 |

两个细节需要知道：

- 托盘图标关闭后，退出程序走面板空白处的右键菜单；
- 「隐藏桌面图标」开启后，退出程序或卸载时会自动恢复显示。

## 数据与隐私

- 配置在 `%APPDATA%\IconDock\`，图标缓存与日志在 `%LOCALAPPDATA%\IconDock\`；
- 不做遥测，唯一的联网行为是检查更新；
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
