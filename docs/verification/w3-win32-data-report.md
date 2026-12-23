# IconDock W3 技术验证报告：Win32 数据获取探针（windows crate 0.101）

- 日期：2026-12-22
- 机器：Windows 11 build 26300，x64，单显示器 2560x1440 @100%
- 工具链：rustc/cargo 1.100.1，`+stable-x86_64-pc-windows-msvc`，MSVC 2022 Build Tools（D:\BuildTools），未用 vcvars
- 依赖：`windows = "0.101"`（windows-core 0.101.0 / windows-link 0.100.0 / windows-strings 0.101.0 / windows-result 0.101.0）、`png 0.17.16`
- 探针工程：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\w3-win32-data\probe\`（src/main.rs 约 600 行，无任何窗口/托盘/热键/UAC，注册表只读）
- 完整输出：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\w3-win32-data\probe-output.txt`
- 图标产物：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\w3-win32-data\icons\`（10 张 PNG，均 256x256 有效）
- 构建日志：`build.log`、`fetch.log`；HideIcons 独立核对：`hideicons-before.txt`、`hideicons-after.txt`
- SHA：不适用（本任务不涉及提交）

以下 windows crate 源码路径前缀统一为
`REG = C:\Users\<user>\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\windows-0.101.0\src\Windows\Win32`。

---

## 结论速览

| # | 验证项 | 结果 | 关键耗时 |
|---|--------|------|----------|
| 1 | 枚举开始菜单快捷方式 | 可行 | 全量 132 条解析 72.69ms（0.551ms/条），含遍历总 77.58ms |
| 2 | 枚举商店应用（AppsFolder） | 可行（需回退 shell:AppsFolder） | 146 条全量枚举 164.29ms |
| 3 | 图标提取 256px + PNG | 可行 | lnk 10-24ms/张，store 28-42ms/张 |
| 4 | 只读 HideIcons | 可行，前后值一致 | 单次查询 <1ms |
| 5 | 显示器与缩放 | 可行 | EnumDisplayMonitors 0.02ms，GetDpiForMonitor 成功 |
| 6 | 全屏检测 | 可行（有朴素算法固有局限） | 单次 0.01ms |
| 7 | 中文拼音排序 | 可行（zh-CN 默认即拼音序） | 9 串排序 0.01ms |
| 8 | 管理员/关机/锁定/睡眠 API | 仅确认签名，未调用 | 不适用 |
| 9 | 系统工具启动方式 | 仅确认，未启动 | 不适用 |

**对 IconDock 的总体判断：所需 Win32 数据获取全部可行，性能量级满足桌面工具需求（首屏数据 <250ms 可完成开始菜单+商店应用全量枚举）。**

---

## 1. 枚举开始菜单快捷方式 —— 可行

做法：`SHGetKnownFolderPath(FOLDERID_Programs / FOLDERID_CommonPrograms)` 取两个目录，`std::fs` 递归收集 `.lnk`，每个用 `CoCreateInstance(ShellLink)` → `IShellLinkW` → `cast::<IPersistFile>()` → `Load(path, STGM_READ)`，再 `GetPath(SLGP_RAWPATH)` / `GetArguments` / `GetWorkingDirectory` / `GetIconLocation`。

实测数据（见 probe-output.txt [1]）：
- FOLDERID_Programs 解析 1.11ms；FOLDERID_CommonPrograms 0.10ms（首次调用含 COM 缓存，第二次显著变快）
- 递归遍历 132 个 .lnk：3.60ms
- 全部解析：成功 132 / 失败 0，总 72.69ms，平均 0.551ms/条（首次运行含 shell32 延迟加载为 91.01ms，0.690ms/条）
- 目标为空（MSI 广告/商店代理）：3 条 —— 这类不能直接 `ShellExecute` 目标文件，应直接启动 .lnk 本身或走 AppsFolder
- 目标已不存在：43 条（主要指向已卸载/移动的程序，IconDock 需要过滤或定期复检）
- 目标扩展名分布：`.exe` 97、`.msc` 9、`.pdf` 6、`.url` 6、`.html` 2、`.chm` 1、`.cmd` 1、无扩展名 7、空目标 3
- 名字含 卸载/uninstall/帮助/help/readme/许可证/license：12 条（建库时应过滤）
- 目标位于 C:\Windows 的系统条目 5 条，目标文件名样例：`powershell.exe, appverif.exe, explorer.exe`（按隐私要求不展示用户条目名称/路径）

源码位置：
- `SHGetKnownFolderPath`：`REG\UI\Shell\mod.rs:3349`，签名 `(rfid: *const GUID, dwflags: KNOWN_FOLDER_FLAG, htoken: Option<HANDLE>) -> Result<PWSTR>`
- `IShellLinkW::GetPath/GetArguments/GetWorkingDirectory/GetIconLocation`：`REG\UI\Shell\mod.rs:42021` 起的 impl 块；`GetPath` 的 `pfd` 参数为裸指针 `*mut WIN32_FIND_DATAW`，可传 `null_mut()`
- `IPersistFile`（含 `Load`）：`REG\System\Com\mod.rs:7439`（注意在 System::Com，不在 UI::Shell）
- `ShellLink` CLSID 常量：`REG\UI\Shell\mod.rs:59285`

## 2. 枚举商店应用（AppsFolder）—— 可行，有一处坑

做法：`SHCreateItemFromParsingName` 拿 `IShellItem` → `BindToHandler(BHID_SFObject)` 转 `IShellFolder` → `EnumObjects(SHCONTF_FOLDERS|SHCONTF_NONFOLDERS)` → `IEnumIDList::Next`（64 个/批）→ `GetDisplayNameOf` + `StrRetToBufW` 取显示名与解析名。

实测数据（probe-output.txt [2]）：
- **`SHGetKnownFolderPath(FOLDERID_AppsFolder)` 返回 0x80004005（E_FAIL）**，探针回退用 `"shell:AppsFolder"` 解析名后一切正常（见"问题与坑"第 4 条）
- 总条目 146；解析名含 `!`（打包应用）14 条；不含 `!` 132 条
- 全量枚举 + 双显示名获取：164.29ms
- 系统自带样例（Microsoft.* 包族名，允许展示）：Windows 安全中心 `Microsoft.SecHealthUI_8wekyb3d8bbwe!SecHealthUI`、计算器 `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`、相机 `Microsoft.WindowsCamera_8wekyb3d8bbwe!App`、记事本 `Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`、Microsoft Store `Microsoft.WindowsStore_8wekyb3d8bbwe!App`

源码位置：
- `SHCreateItemFromParsingName<P0, P1, T>`：`REG\UI\Shell\mod.rs:2711`，`P1: Param<IBindCtx>`，传 `None::<&IBindCtx>` 即可
- `BHID_SFObject`（即 SDK 的 BHID_SF，0.101 改名）：`REG\UI\Shell\mod.rs:6253`
- `IShellFolder::EnumObjects`：`REG\UI\Shell\mod.rs:37435`，`grfflags: u32`（`_SHCONTF` 无 `BitOr`，需 `.0` 手动或）
- `IShellFolder::GetDisplayNameOf`：`REG\UI\Shell\mod.rs:37481`，flags 类型是 **`SHGDNF`**（不是 IShellItem 用的 `SIGDN`）；取"包族名!应用ID"解析名用 `SHGDN_FORPARSING`，显示名用 `SHGDN_NORMAL`（常量在同文件 :57823-:57827）
- `IEnumIDList::Next(&mut [*mut ITEMIDLIST], Option<*mut u32>) -> HRESULT`：`REG\UI\Shell\mod.rs` impl 块（返回 HRESULT 而非 Result，S_FALSE 用 fetched==0 判退出）
- `StrRetToBufW`：`REG\UI\Shell\mod.rs:5024`（feature `Win32_UI_Shell_Common`），会代为释放 STRRET 内的 CoTaskMem 字符串
- `FOLDERID_AppsFolder` GUID：`REG\UI\Shell\mod.rs:8806`

## 3. 图标提取（IShellItemImageFactory → HBITMAP → RGBA → PNG）—— 可行

做法：对条目路径 `SHCreateItemFromParsingName` 拿 `IShellItemImageFactory` → `GetImage(SIZE{256,256}, SIIGBF_ICONONLY|SIIGBF_BIGGERSIZEOK)` → `GetObjectW(BITMAP)` 取尺寸 → `GetDIBits` 32 位 top-down BGRA → 交换 R/B 得 RGBA（alpha 全 0 时强制 255）→ png crate 编码。失败自动降级 192/128/96/64/48/32。

实测数据（probe-output.txt [3]，10 张全部 256x256 一次命中，未触发降级）：

| 文件 | 尺寸 | 字节 | 耗时 |
|------|------|------|------|
| icons\lnk_00.png | 256x256 | 59390 | 23.92ms |
| icons\lnk_01.png | 256x256 | 10522 | 12.03ms |
| icons\lnk_02.png | 256x256 | 37673 | 11.18ms |
| icons\lnk_03.png | 256x256 | 57003 | 12.99ms |
| icons\lnk_04.png | 256x256 | 29960 | 10.35ms |
| icons\store_00.png | 256x256 | 22313 | 42.31ms |
| icons\store_01.png | 256x256 | 28040 | 28.60ms |
| icons\store_02.png | 256x256 | 38207 | 29.50ms |
| icons\store_03.png | 256x256 | 25812 | 28.00ms |
| icons\store_04.png | 256x256 | 37387 | 30.30ms |

已人工抽查 2 张（lnk_00、store_02 相机图标），颜色/透明通道正确，无 BGR 错乱、无全黑。文件名用序号（lnk_XX/store_XX），不关联用户条目名。

坑：商店应用的裸解析名（`包族名!应用ID`）直接传 `SHCreateItemFromParsingName` 返回 **0x80070002（找不到文件）**，必须挂前缀 `shell:AppsFolder\包族名!应用ID`（探针已实现双路径尝试）。

源码位置：
- `IShellItemImageFactory::GetImage(size: SIZE, flags: SIIGBF) -> Result<HBITMAP>`：`REG\UI\Shell\mod.rs` impl 块
- `SIIGBF_ICONONLY`(:58337)=4、`SIIGBF_BIGGERSIZEOK`(:58334)=1，newtype 实现 `BitOr`
- `GetObjectW`：`REG\Graphics\Gdi\mod.rs:1209`；`GetDIBits`：同文件 :1024；`CreateCompatibleDC` :216；`DeleteDC` :474；`DeleteObject` :489；`HBITMAP -> HGDIOBJ` 有 `From` 转换（同文件 :5557）
- `BITMAP` 结构：`REG\Graphics\Gdi\mod.rs:2450`；`BITMAPINFOHEADER`：同文件（字段保持 SDK 原名 biSize/biWidth/...）

## 4. 只读读取 HideIcons —— 可行，确认未改动

- 探针运行前读取：`类型 REG_DWORD, 值 0 (显示桌面图标)`
- 探针运行后读取：`类型 REG_DWORD, 值 0`（一致）
- 独立第三方核对（PowerShell GetItem/GetValueKind，非探针代码）：运行前 `DWord / 0`（hideicons-before.txt），运行后 `DWord / 0`（hideicons-after.txt）
- 该键当前值 0 表示"不隐藏桌面图标"；值不存在时探针也能正确报"值不存在"

源码位置：`RegOpenKeyExW`：`REG\System\Registry\mod.rs:420`；`RegQueryValueExW`：同文件 :546；常量 `KEY_READ` :827、`REG_DWORD` :1679。全程只带 `KEY_READ`。

## 5. 显示器与缩放 —— 可行

- `EnumDisplayMonitors` 返回 1，耗时 0.02ms
- 显示器 #1：`\\.\DISPLAY1`，矩形 (0,0,2560,1440)，`GetDpiForMonitor(MDT_EFFECTIVE_DPI)` = 96x96，即 100%（GetDpiForMonitor 返回 Result，调用成功）
- 探针先 `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` 成功，坐标为物理像素

源码位置：
- `EnumDisplayMonitors`：`REG\Graphics\Gdi\mod.rs:598`；回调类型 `MONITORENUMPROC = Option<unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL>`：同文件 :6097
- `GetMonitorInfoW`：同文件 :1182（参数是 `*mut MONITORINFO`，传 `MONITORINFOEXW` 首字段同布局可强转）
- `GetDpiForMonitor`：`REG\UI\HiDpi\mod.rs:43`，`MDT_EFFECTIVE_DPI` 同文件 :281
- **Shcore 链接说明**：该函数声明的导入库是 API set `"api-ms-win-shcore-scaling-l1-1-1.dll"`（源码 :44 可见），windows crate 通过 `windows-link` 的 `link!` 宏生成 `#[link(kind = "raw-dylib", import_name_type = "undecorated")]`（`windows-link-0.100.0\src\lib.rs:13`），**构建自动完成，无需手工链 Shcore.lib，也无需 vcvars**。所需 feature：`Win32_UI_HiDpi`（+ `Win32_Graphics_Gdi` gate）。

## 6. 全屏检测 —— 可行（有固有局限）

实现：`GetForegroundWindow` → `GetAncestor(GA_ROOT)` 等于 `GetShellWindow()` 则判桌面排除；类名 `Shell_TrayWnd` 判任务栏排除；`GetWindowRect` 与 `MonitorFromWindow(MONITOR_DEFAULTTONEAREST)` + `GetMonitorInfoW` 的 rcMonitor 做覆盖比较。只读采样一次，未改动前台窗口。

实测：判定 = `true`；前台窗口类名 `waApplication Window`；窗口矩形 (0,0,2560,1440) 与显示器矩形完全重合；耗时 0.01ms。

**固有局限（必须写进 IconDock 设计）**：无边框最大化窗口的 GetWindowRect 也可能恰好覆盖整个显示器，朴素矩形比较无法区分"真全屏"与"无边框最大化"。若要精确区分，后续可叠加窗口样式判断（WS_CAPTION 缺失）或 DWM 属性，本次仅按任务要求实现矩形比较，未做扩展（未验证扩展方案）。

源码位置：`GetForegroundWindow`：`REG\UI\WindowsAndMessaging\mod.rs:949`；`GetShellWindow` 同文件 :1174；`GetWindowRect` :1276（返回 `Result<()>`）；`GetAncestor` :781；`GetClassNameW(hwnd, &mut [u16])` :866；`MonitorFromWindow`：`REG\Graphics\Gdi\mod.rs:1607`。

## 7. 中文拼音排序 —— 可行，zh-CN 默认排序即拼音序

`CompareStringEx("zh-CN", flags, &[u16], &[u16], None, None, None)`，返回 `COMPARESTRING_RESULT` 与 `CSTR_EQUAL` 比较。

实测排序结果（两种 flags 输出一致，9 串排序 0.01ms）：

```
默认标志(0)：7-Zip | QQ | Visual Studio Code | WeChat | 阿里云盘 | 百度网盘 | 钉钉 | 网易云音乐 | 微信
SORT_STRINGSORT：同上
```

即：数字/西文按字母表在前，中文按拼音（阿里 a < 百度 b < 钉钉 d < 网易 wǎng < 微信 wēi，wang<wei 由第二字母 a<e 决定；WeChat 与微信同首字母 w 时按后续字符比较）。与资源管理器的中文名排序一致，**无需额外标志，默认 flags(0) 即可**；SORT_STRINGSORT 在本组样例上无差异（它只影响连字符/标点作为可排序字符的场景，IconDock 用默认即可）。

源码位置：`CompareStringEx`：`REG\Globalization\mod.rs:13`（string 参数为 `&[u16]` 切片，带长度，无 NUL 之忧）；`CSTR_EQUAL` 同文件 :7262；`SORT_STRINGSORT` :11781。feature：`Win32_Globalization`。

## 8. 管理员启动 / 关机 / 重启 / 注销 / 锁定 / 睡眠 —— 仅确认签名（按任务要求未调用）

全部在 0.101 源码中核实（feature 名 + 签名 + 行号）：

| API | 源码位置（REG\ 下） | 签名 | 用法要点 |
|-----|---------------------|------|----------|
| `ShellExecuteExW` | `UI\Shell\mod.rs:4459` | `(pexecinfo: *mut SHELLEXECUTEINFOW) -> Result<()>` | 提权：`lpVerb = "runas"`，`lpFile = 程序路径`，`fMask = SEE_MASK_DEFAULT(0)`，`nShow = SW_SHOWNORMAL(1)`；UAC 由 shell 弹出 |
| `ExitWindowsEx` | `System\Shutdown\mod.rs:23` | `(uflags: EXIT_WINDOWS_FLAGS, dwreason: SHUTDOWN_REASON) -> Result<()>` | 注销 `EWX_LOGOFF(0)`、关机 `EWX_SHUTDOWN(1)`、重启 `EWX_REBOOT(2)` |
| `InitiateShutdownW` | `System\Shutdown\mod.rs:37` | `(lpmachinename, lpmessage, dwgraceperiod: u32, dwshutdownflags: SHUTDOWN_FLAGS, dwreason: SHUTDOWN_REASON) -> u32` | `SHUTDOWN_SHUTDOWN(1)` / `SHUTDOWN_RESTART(4)` |
| `LockWorkStation` | `System\Shutdown\mod.rs:82` | `() -> Result<()>` | 锁定，无参数 |
| `SetSuspendState` | `System\Power\mod.rs:511` | `(bhibernate: u8, bforce: u8, bwakeupeventsdisabled: u8) -> u8` | 睡眠 (0,0,0)；休眠 (1,0,0) |
| `IsPwrSuspendAllowed` / `IsPwrHibernateAllowed` / `IsPwrShutdownAllowed` | `System\Power\mod.rs:93 / :83 / :88` | `() -> u8` | 判断睡眠/休眠/关机权限是否可用（休眠是否开启可用 IsPwrHibernateAllowed 探测） |

运行时行为（实际提权弹窗、真实关机流程）按任务要求未执行，未验证。

## 9. 系统工具启动方式 —— 仅确认（按任务要求未启动）

统一 API：`ShellExecuteExW`，`lpFile` 填下表值，`lpParameters` 一般为空（显示桌面例外），`nShow = SW_SHOWNORMAL`，`fMask = SEE_MASK_DEFAULT`：

| 工具 | lpFile / 参数 |
|------|---------------|
| 此电脑 | `"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"` |
| 回收站 | `"::{645FF040-5081-101B-9F08-00AA002F954E}"` |
| 控制面板 | `"control.exe"`（或 `shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}`） |
| 设置 | `"ms-settings:"`（子页如 `ms-settings:display`、`ms-settings:network`） |
| 任务管理器 | `"taskmgr.exe"` |
| 运行 | `"shell:::{2559A1F3-21D7-11D4-BDAF-00104B60C9C1}"` |
| 网络连接 | `"shell:::{992CFFA0-F557-101A-88EC-00DD010CCC48}"`（或 `ncpa.cpl`、`ms-settings:network`） |
| 显示桌面 | `lpFile = "explorer.exe"`，`lpParameters = "shell:::{3080F90D-D7AD-11D9-BD98-0000947B0257}"` |

CLSID 方案也可统一写成 `explorer.exe /e,::{CLSID}` 的参数形式（同走 ShellExecuteExW 启动 explorer）。全部未实际启动，打开效果未验证。

---

## 遇到的问题与坑（全部已解决，附绕法）

1. **`Win32_UI_Shell_Common` 是独立 feature**。`STRRET`/`ITEMIDLIST`/`StrRetToBufW`，以及 `IEnumIDList::Next`、`IShellFolder::GetDisplayNameOf` 两个方法本身，都被 `#[cfg(feature = "Win32_UI_Shell_Common")]` gate 住（`REG\UI\Shell\mod.rs:2`、:5022）。不开它方法直接"不存在"。Cargo.toml 需同时开 `Win32_UI_Shell` + `Win32_UI_Shell_Common`。
2. **`IShellFolder::GetDisplayNameOf` 的 flags 类型是 `SHGDNF` 不是 `SIGDN`**（`SIGDN_*` 常量属于 `IShellItem::GetDisplayName`）。取解析名用 `SHGDN_FORPARSING`，效果等价 `SIGDN_DESKTOPABSOLUTEPARSING`。
3. **`_SHCONTF` newtype 没有 `BitOr`**（与 `SIIGBF` 不同），需 `SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0` 再 `as u32`（EnumObjects 形参是裸 `u32`）。
4. **`SHGetKnownFolderPath(FOLDERID_AppsFolder)` 在本机返回 0x80004005**（虚拟文件夹不给路径）。绕法：直接解析 `"shell:AppsFolder"`，SHCreateItemFromParsingName 接受。IconDock 实现时应写回退。
5. **商店应用图标要用 `shell:AppsFolder\包族名!应用ID`**。裸解析名 `SHCreateItemFromParsingName` 报 0x80070002。探针采用"先裸名后加前缀"双尝试。
6. **`GetDpiForMonitor` 无需手工链 Shcore.lib**：windows 0.101 全部外部函数走 `windows-link` 的 `link!` 宏 → `#[link(kind = "raw-dylib")]`（`windows-link-0.100.0\src\lib.rs:13`），Shcore 的 API set（`api-ms-win-shcore-scaling-l1-1-1.dll`）自动解析，MSVC 自动定位，无 vcvars。
7. **`windows::core::BOOL` 不再是 `i32` 别名**：判真假用 `.as_bool()`，不能 `== 0`；`EnumDisplayMonitors`/`GetMonitorInfoW` 返回它。
8. **`CoCreateInstance` 需显式泛型标注**：`CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)`，否则 T 无法推断。
9. **png crate 0.17 的深度枚举叫 `png::BitDepth::Eight`**（不是 `Depth`）。
10. **`IEnumIDList::Next` 返回 `HRESULT` 而非 `Result`**：S_FALSE（fetched==0）作正常退出处理；每个 pidl 用完须 `CoTaskMemFree`。
11. **0.101 的字符串工具**：`w!` 宏从 `windows::core::w!` 取（`windows-strings-0.101.0\src\literals.rs:11`）；`PWSTR::to_string() -> Result<String>`（`windows-strings-0.101.0\src\pwstr.rs:61`）；`&HSTRING` 实现了 `Param<PCWSTR>` 可直接传参（`windows-core-0.101.0\src\lib.rs:89`）。
12. **隐私处理**：探针输出只含计数、类型分布、系统组件目标文件名样例（powershell.exe/appverif.exe/explorer.exe）与 Microsoft.* 系统包族名样例；图标文件以序号命名。用户第三方条目名称/路径零输出。

## 未验证项

- 第 8 项各 API 的运行时行为（提权 UAC 弹窗、真实注销/关机/睡眠/休眠）——按任务要求只确认签名未调用。
- 第 9 项各系统工具的实际打开效果——按任务要求未启动。
- 多显示器、非 100% 缩放、DPI 切换运行时变化（本机单显示器 100%，GetDpiForMonitor 只验证了单屏 96 DPI 值）。
- 图标降级路径（本机 10 张全部 256 一次命中，192 及以下分支未触发）。
- 3 条空目标快捷方式（MSI 广告类）的替代启动方式（未实现 MSI 解析，仅识别计数）。
- 无边框最大化与真全屏的区分扩展方案。

## 产物清单

- 探针工程：`...\w3-win32-data\probe\`（Cargo.toml、src\main.rs、target\release\w3probe.exe）
- 完整输出：`...\w3-win32-data\probe-output.txt`（83 行）
- 图标：`...\w3-win32-data\icons\lnk_00..04.png`、`store_00..04.png`（10 张，均 256x256）
- HideIcons 核对：`...\w3-win32-data\hideicons-before.txt`、`hideicons-after.txt`
- 构建日志：`...\w3-win32-data\build.log`、`fetch.log`
