# W2 构建矩阵报告：Slint 1.19.1 特性组合 × 运行时 DLL 依赖

SHA：不适用

## 环境与方法

- 机器：Windows 11 build 26300，Git Bash；MSVC 2022 Build Tools（D:\BuildTools）+ Windows SDK 10.0.26100，rustc 自动探测，未用 vcvars。
- 工具链：`"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc`（默认工具链 gnu 不可用，未使用）。
- 每组合执行：删除 target → `cargo build --release`（记录 Finished 耗时与 exe 字节数）→ `ldd` 列 DLL → 再删 target 以 `-v` 重建取完整命令日志（搜 cl.exe/link.exe/clang/lib.exe）→ `cargo tree -e normal` 与 `cargo tree -e normal,build` 统计依赖。
- DLL 列表来源：cygwin ldd 3.6.10（Git Bash 自带）。全部组合按 a、b、c、d 顺序串行构建。
- 最小应用：`export component MainWindow inherits Window`（no-frame、always-on-top、background transparent、内含圆角 Rectangle）+ `export component AppTray inherits SystemTrayIcon`（clicked 回调）；Rust 侧 `MainWindow::new()` 后 `hide()` + `show()`，不进事件循环，未运行任何 GUI。
- 源码以 registry 源码核对后编写，全部组合使用同一份 `ui/app.slint` 与 `build.rs`（slint-build =1.19.1）。

## 主表

| 组合 | 依赖定义 | 是否成功 | Finished 耗时 | exe 字节数 | ldd 见 VCRUNTIME140.dll | 调用 C/C++ 编译器 | 依赖数（normal / normal+build） |
|---|---|---|---|---|---|---|---|
| comb-a | slint =1.19.1 默认特性 | 是 | 3m 19s | 11,924,992 | **有** | 否 | 252 / 261 |
| comb-b | slint =1.19.1，default-features=false，features=[std, backend-winit, renderer-skia, renderer-software, system-tray, raw-window-handle-06, compat-1-2] | **否（EXIT=101）** | 无 Finished | 无产物 | 未验证（无产物） | 未实际调用（skia-bindings 在找 clang-cl 阶段 panic；若 LLVM 存在则会调用 clang-cl 编译 C++） | 271 / 301 |
| comb-c | comb-a + global-hotkey 0.11 + windows 0.101（5 个 Win32 feature） | 是 | 3m 27s | 11,969,024 | **有** | 否 | 267 / 276 |
| comb-d | comb-a + `.cargo/config.toml` `rustflags=["-C","target-feature=+crt-static"]` | 是 | 3m 11s | 12,086,784 | **无（消失）** | 否 | 252 / 261 |

-v 重建耗时：a=3m 05s，b=失败（无 Finished），c=2m 58s，d=3m 04s。

## 关键 DLL 判定（ldd 输出）

| 组合 | VCRUNTIME140.dll | VCRUNTIME140_1.dll | MSVCP140.dll | ucrtbase.dll | api-ms-win-crt-* | msvcp_win.dll |
|---|---|---|---|---|---|---|
| comb-a | 有 | 无 | 无 | 有 | 无 | 有 |
| comb-b | 未验证 | 未验证 | 未验证 | 未验证 | 未验证 | 未验证 |
| comb-c | 有 | 无 | 无 | 有 | 无 | 有 |
| comb-d | **无** | 无 | 无 | 有 | 无 | 有 |

comb-a 与 comb-d 的导入表差异恰好只有一项：comb-a 有 VCRUNTIME140.dll，comb-d 无；其余 29 个 DLL 完全一致。crt-static 精确移除了这一个非系统 DLL 依赖，代价是 exe 增大约 160 KB（11,924,992 → 12,086,784）。

## 各组合完整 DLL 列表（ldd，按字母排序）

comb-a（30 个）：
ntdll.dll, KERNEL32.DLL, KERNELBASE.dll, apphelp.dll, shlwapi.dll, ucrtbase.dll, user32.dll, win32u.dll, GDI32.dll, gdi32full.dll, msvcp_win.dll, shell32.dll, comctl32.dll（WinSxS 5.82）, oleaut32.dll, ADVAPI32.dll, uiautomationcore.dll, combase.dll, RPCRT4.dll, msvcrt.dll, opengl32.dll, sechost.dll, ole32.dll, dwmapi.dll, bcryptprimitives.dll, GLU32.dll, imm32.dll, dwrite.dll, dxcore.dll, uxtheme.dll, VCRUNTIME140.dll

comb-b：无产物，未验证。

comb-c（30 个）：与 comb-a 相同的列表（dwmapi.dll 同样存在——Slint winit 后端本身链接它，comb-c 显式调用的 DwmSetWindowAttribute 未新增 DLL）。

comb-d（29 个）：= comb-a 列表去掉 VCRUNTIME140.dll。唯一非"Windows 自带"候选项已消除；剩余全部为 Win10/11 系统组件（含 ucrtbase.dll、msvcp_win.dll——均为操作系统自带，非 VC++ Redistributable 组件）。

## 是否调用 C/C++ 编译器（-v 日志分析）

| 组合 | cl.exe | clang | lib.exe | link.exe | cc-crate "running:" 输出 | 结论 |
|---|---|---|---|---|---|---|
| comb-a | 0 | 0 | 0 | 0 | 0 | 无 C/C++ 编译器；链接由 rustc 内部驱动 MSVC link.exe（不出现在 cargo -v 顶层命令行）。依赖树无 cc/cmake/nasm/bindgen |
| comb-b | 0（3 次"clang-cl.exe"路径字符串，非调用） | 0 次实际调用 | 0 | 0 | — | skia-bindings build script 在 "STARTING A FULL BUILD" 后依次探测 C:\Program Files\LLVM\bin\clang-cl.exe、C:\LLVM\bin\clang-cl.exe、scoop LLVM，均不存在，panic 退出。若 LLVM 存在会调用 clang-cl 编译 Skia C++ |
| comb-c | 0 | 0 | 0 | 0 | 0 | 无 C/C++ 编译器。windows 0.101 与 global-hotkey 0.11 均纯 Rust（windows_x86_64_msvc 的 build script 只链接导入库 .lib，不编译 C） |
| comb-d | 0 | 0 | 0 | 0 | 0 | 无 C/C++ 编译器 |

## 带原生代码的依赖分布

- skia-bindings 0.157.0 + skia-safe 0.157.0（+build 依赖 bindgen 0.73.2）：仅 comb-b。
- servo-fontconfig / freetype / harfbuzz / cmake / cc：所有组合均未出现（femtovg/software 渲染路线为纯 Rust，字体用 swash/skrifa/parley，全部纯 Rust）。

## 遇到的问题

1. **comb-b 构建失败（EXIT=101，两次复现）**。根因链条（build-b.log / build-b-verbose.log）：
   - skia-bindings 0.157.0 build script 先尝试下载预编译包 `https://github.com/rust-skia/skia-binaries/releases/download/0.157.0/skia-binaries-30669978c3f39a73e8a7-x86_64-pc-windows-msvc-d3d-ganesh-gl-jpegd-jpege-pdf.tar.gz`，第一次 curl error 56（Connection was reset），第二次 curl error 28（连接超时）；本机直连 github.com:443 验证超时，网络阻断稳定复现（crates.io 正常，仅 GitHub release 下载不可达）。
   - 回退本地完整构建（STARTING A FULL BUILD）需要 clang-cl.exe，三个标准路径均未找到，panic "Unable to locate LLVM installation"（windows.rs:32）。本机只有 MSVC cl（skia-bindings 不接受 MSVC cl 编译 Skia）。
   - 未安装任何软件，按任务约束只记录不修复。含义：renderer-skia 特性在"干净 CI/用户机"上不可复现构建，除非 (a) GitHub 预编译下载可达，或 (b) 预装 LLVM。
2. **comb-c 首次编译失败（我方探针源码错误，非依赖问题）**：global-hotkey 0.11 的 API 与旧版不同——`HotKey` 字段为 `mods`/`key`/`repeat`/`id`（无 `modifiers`），`GlobalHotKeyManager::new()` 不再接受 HotKey 参数（快捷键改走 `register()`，`HotKey::new(Option<Modifiers>, Code)`）；修正后第二次又报 `GetForegroundWindow` 需 unsafe（windows 0.101 全 API unsafe）。修正后完整构建通过。两次失败均以删 target 的完整重建重新计时，最终 3m 27s 为干净数据。
3. **feature 名核对**：任务给 comb-b 的 7 个 feature 名全部存在于 slint-1.19.1 的 Cargo.toml（std、backend-winit、renderer-skia、renderer-software、system-tray、raw-window-handle-06、compat-1-2），无需改名重试。值得注意的是 **default 特性 = [std, backend-default, renderer-femtovg, renderer-software, accessibility, compat-1-2, system-tray]**——默认已含 system-tray 与 compat-1-2，SystemTrayIcon 元素无需显式 feature 即可用。
4. `cargo tree --edges build` 语义坑：它只展开根的直接 build-dependencies 边（slint-build 显示为叶子），改用 `cargo tree -e normal,build` 统计（各组合两个数字都记录）。

## 结论

1. Slint 1.19.1 + msvc 工具链（stable-x86_64-pc-windows-msvc，无需 vcvars）编译链接成功：默认特性（comb-a）、默认特性+global-hotkey+windows crate（comb-c）、默认特性+crt-static（comb-d）三条路线全部通过。
2. **"单一 exe、无额外运行库"承诺可以实现**：comb-d 证明 `-C target-feature=+crt-static` 能去掉 VCRUNTIME140.dll；产物剩余 29 个导入 DLL 全部为 Windows 10/11 自带系统组件。代价 exe +160 KB。未验证项：crt-static 与 renderer-skia 组合（skia 预编译静态库与 crt-static 的兼容性），因 comb-b 本身构建失败而未验证。
3. **renderer-skia 是发布风险点**：构建依赖 GitHub 预编译下载或本地 LLVM/clang-cl，二者在本机环境均不可得，comb-b 无法出产物。若 IconDock 需要 skia 渲染，必须预装 LLVM 或保证 CI 网络可达 rust-skia/skia-binaries；否则应走默认 femtovg/software 渲染。
4. 构建过程（除 skia 外）不需要 C/C++ 编译器，femtovg/software 路线纯 Rust；MSVC link.exe 由 rustc 内部调用，不构成对 Build Tools 之外工具的依赖。
5. 组合间 exe 大小相近（11.9–12.1 MB，未 strip、含调试信息路径），依赖规模 252–301 包。

## 产物路径

- 报告：C:\Users\<user>\AppData\Local\Temp\icondock-spike\w2-build-matrix\report.md
- 项目：...\w2-build-matrix\comb-a|comb-b|comb-c|comb-d\（Cargo.toml / build.rs / src\main.rs / ui\app.slint；comb-d 另有 .cargo\config.toml）
- 日志：各组合目录下 build-{a,b,c,d}.log、build-{a,c,d}-verbose.log、build-b-verbose.log、ldd-{a,c,d}.txt、tree-{normal,nb}-{a,b,c,d}.txt
- exe：comb-a\target\release\comb-a.exe（11,924,992 B）、comb-c\target\release\comb-c.exe（11,969,024 B）、comb-d\target\release\comb-d.exe（12,086,784 B）
