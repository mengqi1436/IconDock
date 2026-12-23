# IconDock G1：运行时行为探针报告（Windows 11 实测）

- 机器：Windows 11 build 26300，单显示器 2560x1440，缩放 100%
- 探针项目：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\g1-runtime-logic\probe\`（slint "=1.19.1" + raw-window-handle-06 + unstable-winit-030、global-hotkey "0.11"、windows "0.101"、image "0.25"（仅 PNG 编码用于截屏保存））
- 运行输出：`run-1.txt`（完整运行）、`run-2.txt` 与 `run-2-blocked.txt`（两次尝试均 `BLOCKED: user active`、退出码 3）；托盘菜单截图：`tray-menu.png`
- 验证方式：探针先做用户空闲门控（GetLastInputInfo 每 2 秒轮询，连续空闲 ≥45 秒才继续，10 分钟上限，超时打印 `BLOCKED: user active` 以退出码 3 结束且不显示任何窗口），运行阶段 12~14 秒自动完成全部注入与测量，鼠标移回起点，热键注销
- **运行次数说明**：run-1 获得完整数据（启动时用户已空闲 1230094 ms，门控立即通过）；此后两次尝试（输出 `run-2-blocked.txt`、`run-2.txt`）均因用户连续活跃使用电脑超过 10 分钟被门控阻塞，未产生第二份完整数据。因此下文"两次一致"仅指 run-1 内部的可复验结构；凡仅凭 run-1 单次支持的结论均已标注。两次 BLOCKED 本身证明了门控按设计工作（不显示窗口、退出码 3）
- SHA：不适用

## 源码结论（运行前静态确认）

1. **托盘实现**（`C:\Users\<user>\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\i-slint-core-1.19.1\items\system_tray\windows.rs`）：
   - 隐藏回调窗口的窗口类名 **`SlintSystemTrayWindow`**（windows.rs:330 `const CLASS_NAME`），通知图标 ID **`TRAY_UID = 1`**（windows.rs:49），回调消息 `WM_TRAYICON = WM_APP+1`（windows.rs:48）
   - 该窗口由 `CreateWindowExW(WINDOW_EX_STYLE(0), CLASS_NAME, ...)` 创建（windows.rs:138-153），`Shell_NotifyIconW(NIM_ADD)`（windows.rs:176）
   - `WM_LBUTTONUP → clicked()`（windows.rs:274-277）；`WM_RBUTTONUP/WM_CONTEXTMENU → TrackPopupMenu`（windows.rs:269、298-323）
   - 探针用 `FindWindowW(L"SlintSystemTrayWindow")` + `GetWindowThreadProcessId` 校验本进程 + `Shell_NotifyIconGetRect(hWnd, uID=1)` 查询图标矩形
2. **global-hotkey 0.11 Windows 实现**（`...\global-hotkey-0.11.0\src\platform_impl\windows\mod.rs`）：
   - `GlobalHotKeyManager::new()` 在调用线程创建类名 `global_hotkey_app` 的隐藏窗口（mod.rs:51-72），`RegisterHotKey` 绑定到该窗口（mod.rs:101）
   - `WM_HOTKEY` 到达后经 `GlobalHotKeyEvent::send()` 写入 crossbeam channel（mod.rs:187-204），事件含 `id` 与 `state`（Pressed/Released，Released 由 10ms WM_TIMER 轮询 GetAsyncKeyState 判定）
   - **要点：manager 的隐藏窗口与 Slint 托盘窗口一样依赖所在线程的消息泵**——必须在 Slint 主线程（winit 事件循环线程）上创建 manager，否则收不到 WM_HOTKEY
3. **winit 0.30.13 事件循环对非 winit 窗口消息的分发**（`...\winit-0.30.13\src\platform_impl\windows\event_loop.rs`）：
   - `dispatch_peeked_messages`（event_loop.rs:389-436）用 `PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE)`（hWndFilter=0 → 本线程**所有**窗口）+ `TranslateMessage` + `DispatchMessageW`（event_loop.rs:408-419）
   - `DispatchMessageW` 把消息送进目标窗口自己的 wndproc，与窗口是否由 winit 创建无关 → **自建 Win32 窗口（同线程）的消息一定会被分发**，这是路 B 成立的机制依据
   - Slint `run_event_loop` 走 `run_app_on_demand`（`i-slint-backend-winit-1.19.1\event_loop.rs:318-350`），循环跑在调用线程
4. **`slint::invoke_from_event_loop`**（`i-slint-core-1.19.1\api.rs:1302`）签名 `FnOnce() + Send + 'static`；`slint::Weak` 非 Send，跨线程闭包不能携带组件句柄 → 探针采用"热键线程 invoke_from_event_loop 置 flag + 主线程 Timer 消费 flag 并 show()"的组合，两段都是 Slint 官方事件循环机制

## 探针结构

- 门控通过后 T0 起表；driver 线程按时间轴注入动作（SendInput/SetCursorPos/截屏/查询），全部走 Win32 与原子计数
- 主线程：BackendSelector(winit+femtovg) → 面板(720x520 居中，先 hide) → 路 A 热区窗口 → 托盘（三项 Menu）→ GlobalHotKeyManager + 注册 Ctrl+Alt+Shift+F9 与 Ctrl+Alt+Delete → 热键事件线程 → on_winit_window_event(Focused) → 主线程 Timer(30ms) 消费 flag（show/hide A/建路 B/quit）
- 时间轴：t=5s 存活检查 → t=5.4s 托盘矩形 → t=6s+ 模拟托盘左键 → t=8s 右键+截图+Esc → t=8.8s 模拟热键 → 确认可见后 800ms 让前台给桌面 → 确认失焦 → 路 A 热区测试 → 路 B 热区测试 → 汇总 → quit → UnregisterHotKey → EXIT
- 注：托盘点击 hover 预热与重试、面板 show 后 SetForegroundWindow 这两处改进在 run-1 之后加入（针对 run-1 暴露的环境/焦点问题），未能在干净环境复跑（run-2 两次均 BLOCKED）

## 逐项结论

### 1. 常驻（hide + 托盘 + run_event_loop）：PASS（run-1 单次）
- 证据（run-1.txt）：
  - `[t=   206 ms] 面板已创建并 hide()`
  - `[t=   207 ms] 托盘组件已创建（图标已 NIM_ADD）`
  - `[t=   208 ms] 进入 run_event_loop()`
  - `[t=  5209 ms] 项1 存活检查：进程仍在运行、事件循环未退出...`（后台线程打印；main 阻塞在 run_event_loop）
  - `[t= 12220 ms] EXIT`，退出码 `exit=0`
- 结论：面板 hide、托盘可见、run_event_loop 常驻 5 秒无退出，运行段全程 12.2 秒 < 20 秒上限

### 2. 托盘图标真实存在（窗口类名 + Shell_NotifyIconGetRect）：PASS（run-1 单次）
- `[t=  5409 ms] 项2 FindWindowW(SlintSystemTrayWindow) = 0xa608ac`（校验属于本进程 pid=22388）
- `[t=  5410 ms] 项2 Shell_NotifyIconGetRect(uID=1) = left=2131 top=1400 right=2155 bottom=1440（24x40）` —— 矩形位于屏幕底部任务栏区域（2560x1440，任务栏约在 y≥1400），尺寸合理
- 加分项（模拟左键点击触发 clicked）：run-1 中 TRAY_CLICKED=0 —— 当时前台是全屏游戏（见"环境干扰"节），注入的点击被 z 序最高的游戏窗口吞掉，未到达任务栏，机制未获验证（未验证：干净环境下的模拟点击触发 clicked）
- 结论：图标注册 + 类名/ID 定位 + 矩形查询成立；模拟点击验证未完成

### 3. 右键菜单：未验证（环境干扰）
- run-1：右键点击 + 300ms 后截图保存成功（`[t= 7949 ms] 项3 菜单截图已保存 tray-menu.png（区域 1943,1140 400x300）`），Esc 发送正常
- 但 `tray-menu.png` 内容为全屏游戏画面（含 "41fps 32毫秒" 覆盖层），无任务栏无菜单——右键点击同样被游戏窗口吞掉，菜单未弹出
- 结论：菜单弹出与截图链路工程上已跑通（截图文件生成、时序正确），但未能拍到菜单本身；未验证

### 4. 全局热键（最关键风险点）：PASS（run-1 单次）
- 机制链路实测全部打通：SendInput 注入 → 系统 RegisterHotKey 匹配 → WM_HOTKEY 发到 global-hotkey 隐藏窗口 → **winit 的 PeekMessageW 泵分发**（与 Slint 同线程）→ crossbeam channel → 热键事件线程 → `slint::invoke_from_event_loop` 注入 → 主线程 Timer show 面板
- run-1 证据：
  - `[t=  208 ms] 热键 Ctrl+Alt+Shift+F9 注册成功`
  - `[t= 8881 ms] 热键线程收到 Pressed #1`
  - `[t= 8881 ms] invoke_from_event_loop 闭包已在事件循环线程执行`
  - `[t= 8933 ms] Timer：panel.show() 已调用`
  - `[t= 9003 ms] 项4 HOTKEY_PRESSED=1 HOTKEY_RELEASED=0 面板HWND=0x4307f8 IsWindowVisible=true`（Released 于 `[t= 9010 ms] 热键线程收到 Released #1` 到达，最终计数 1）
- 结论：HOTKEY_PRESSED=1 ≥ 1 且 IsWindowVisible=true；**Slint(winit) 事件循环能正确分发 global-hotkey 事件并从事件循环 show 窗口**——方案最大风险点排除
- 重要发现（对 IconDock 设计的影响）：**后台进程单纯 `window.show()` 不会获得前台/键盘焦点**（run-1 中面板可见但焦点事件全程为 0，前台是全屏游戏）。真实方案必须在收到 WM_HOTKEY 后显式 `SetForegroundWindow(面板)`——RegisterHotKey 的接收进程此时具备前台切换权限（探针已按此改进，待复验）

### 5. 失焦隐藏（on_winit_window_event Focused(false) → hide）：未验证（前置条件不成立）
- run-1：`[t= 10603 ms] 项5 FOCUS_LOST=0 FOCUS_GAINED=0 IsWindowVisible=true`
- 原因：面板 show 后从未获得焦点（后台进程 + 前台全屏游戏，Windows 不让后台进程抢前台），"800ms 后把前台让给桌面"无从触发失焦。事件回调本身已正确挂接（on_winit_window_event 注册成功、未报错），但 Focused(false) → hide 链路未被触发
- 探针已改为"show 后 SetForegroundWindow(面板)"以补全前置条件，因 run-2 两次 BLOCKED 未复验
- 结论：未验证；同时暴露方案要点——**失焦隐藏依赖 show 后显式 SetForegroundWindow**

### 6. 边缘热区（第二关键风险点）：两条路都 PASS（run-1 单次）
- **路 A（Slint 窗口）可行**：no-frame + always-on-top + transparent 的 2px 窗口能接收鼠标进入
  - `[t=  864 ms] 路 A 热区窗口 HWND = 0x79072c`
  - `[t= 10904 ms] 项6A 路 A 窗口 exstyle=0x40118 WS_EX_TRANSPARENT=false`（0x40118 = WS_EX_APPWINDOW|WS_EX_WINDOWEDGE|WS_EX_ACCEPTFILES|WS_EX_TOPMOST；**无 WS_EX_TRANSPARENT(0x20)，无 WS_EX_LAYERED(0x80000)**，鼠标消息不会穿透）
  - `[t= 10904 ms] 项6A SetCursorPos(1280,1) 进入路 A 热区` → `[t= 10909 ms] 路 A entered #1`（5ms 内触发）→ `[t= 11404 ms] 项6A EDGE_A_ENTER=1 EDGE_A_EXIT=0`
  - TouchArea `changed has-hover` 即时触发，无需点击
- **路 B（Win32 窗口）可行**：winit 事件循环确实分发非 winit 窗口的消息
  - `[t= 11429 ms] 路 B Win32 热区窗口已创建 hwnd=0xcb0868`（WS_POPUP + WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST，无 WS_EX_TRANSPARENT）
  - 创建时鼠标恰悬停在热区（路 A 测试后停在 (1280,1)），`[wndproc-B] WM_MOUSEMOVE #1..#3` 立即到达；`[t= 11704 ms] SetCursorPos(1280,1)` 后 `[t= 12205 ms] 项6B EDGE_B_MOUSEMOVE（wndproc 计数）= 30` ≥ 1
  - 机制解释（源码依据见上文"源码结论 3"）：`dispatch_peeked_messages` 对本线程全部窗口 `DispatchMessageW`
- 结论：两条路均触发计数 ≥1（run-1 单次内部互不污染：路 A hide 后才建路 B）；IconDock 可优先选路 A（纯 Slint，代码量小），路 B 作备用

### 7. 热键被占用（注册失败返回错误而非 panic）：PASS（run-1 单次）
- `[t=  208 ms] 项7 Ctrl+Alt+Delete 注册被拒绝（预期）: AlreadyRegistered(HotKey { mods: Modifiers(ALT | CONTROL), key: Delete, repeat: false, id: 589896 })`
- global-hotkey 把 Win32 错误 1409（ERROR_HOTKEY_ALREADY_REGISTERED）映射为 `GlobalHotKeyError::AlreadyRegistered`，程序继续运行未 panic；Ctrl+Alt+Delete 属 SAS 保留组合，系统以"已注册"拒绝

### 8. 清理与二次注册：部分验证
- run-1 退出前：`[t= 12220 ms] 热键已注销（UnregisterHotKey 成功）`；`[t= 12205 ms] 鼠标已移回起点 (2323,0)`；退出码 0
- "第二次运行能成功注册同一热键"未获直接证据：run-2 的两次尝试都在门控阶段即退出（未走到热键注册）。间接证据：UnregisterHotKey 显式调用成功返回；且 GlobalHotKeyManager Drop 会 DestroyWindow（窗口销毁时系统自动注销其热键）。标注：部分验证

## 环境干扰记录（影响 run-1 两项结果的原因）

- run-1 运行时前台是一个全屏游戏（启动时用户键鼠已空闲 1230094 ms ≈ 20.5 分钟，符合门控；截图 `tray-menu.png` 显示游戏画面与 "41fps 32毫秒" 覆盖层，证明运行时前台为全屏游戏窗口——用户可能用手柄游玩，手柄输入不计入 GetLastInputInfo）：
  - 模拟托盘左键/右键点击 (2143,1420) 的输入被 z 序最高的全屏游戏窗口吞掉，未到达任务栏 → TRAY_CLICKED=0、菜单未弹出
  - 面板 show 后未获得焦点（后台进程 + 全屏前台）→ Focused 系列计数为 0
  - 热区两路不受影响：热区窗口 TOPMOST，z 序高于全屏游戏窗口，鼠标消息仍归热区
  - 热键不受影响（全局键盘热键与前台无关）
- run-2 探针已增加 `[env] 前台窗口` 日志行与焦点修正，但两次尝试均 BLOCKED，未能取得干净环境的第二份数据

## 遇到的问题与限制

1. TouchArea 的悬浮属性名是 `has-hover` 而非 `hovered`（i-slint-compiler-1.19.1\builtin_elements.rs:1400），正确写法 `changed has-hover => {}`
2. `slint::Weak` 不满足 `Send`，热键事件线程的 `invoke_from_event_loop` 闭包无法携带面板句柄；需要 flag + 主线程 Timer 中转（均为官方机制，无稳定性风险）
3. 模拟点击托盘图标对前台环境敏感：全屏应用吞输入。探针改进版已加 hover 预热与一次重试，未复验
4. `Shell_NotifyIconGetRect` 在 windows 0.101 中是单参数 API（`fn(identifier: *const NOTIFYICONIDENTIFIER) -> Result<RECT>`），返回矩形而非出参
5. `GetCursorPos`/`SetCursorPos` 在 windows crate 中属 `Win32::UI::WindowsAndMessaging` 而非 `KeyboardAndMouse`；`VK_ALT` 不存在，用 `VK_MENU`
6. 门控的设计在本次验证中经受了两种情形的检验：用户长时间空闲（run-1 立即通过）与用户持续活跃（run-2 两次 10 分钟超时 BLOCKED，不显示任何窗口）

## 运行时间与门控汇总

- run-1：门控立即通过（空闲 1230094 ms），运行段 t=0 → 12220 ms（12.2 秒 < 20 秒），退出码 0
- run-2 尝试 1（`run-2-blocked.txt`）：等待 10 分钟后 `BLOCKED: user active`，退出码 3，无窗口显示
- run-2 尝试 2（`run-2.txt`）：等待 10 分钟后 `BLOCKED: user active`，退出码 3，无窗口显示

---

# 补跑（门控 v3）

## 补跑背景与门控改造

首轮遗留三个未完成项（项 5 失焦隐藏、项 3 右键菜单、项 2 模拟点击），且 run-1 的门控曾放过全屏游戏打扰用户。补跑前对门控做了 v3 改造（`probe\src\main.rs` 的 `wait_user_idle`）：

1. 键鼠连续空闲 ≥45 秒（GetLastInputInfo；idle 回退才认定新输入）
2. 前台不是全屏窗口：`GetForegroundWindow` + `GetWindowRect` 与 `MonitorFromWindow`/`GetMonitorInfoW` 的显示器矩形比较；排除 `GetShellWindow`、`GetDesktopWindow`、类名 `Shell_TrayWnd`、`Progman`；前台全屏即重置空闲计时
3. 手柄无输入：每 2 秒对索引 0..3 调 `XInputGetState`（windows 0.101 feature `Win32_UI_Input_XboxController`），`dwPacketNumber` 变化即重置
4. **前台进程不是提升（管理员）权限**（补跑过程中新增）：`OpenProcessToken`+`GetTokenInformation(TokenElevation)`；查询失败按 elevated 保守处理。原因见下文"run-3 失败批次"
5. 等待上限 60 分钟；超时打印 `BLOCKED: user active`，退出码 3，不显示任何窗口

放行时记录前台类名/是否全屏/是否提升，写入输出首行。截图功能完全移除（`screenshot_png` 已删，无任何截屏调用）；项 3 改为枚举类名 `#32768` 的本进程弹出菜单窗口作为证据。

## run-3 失败批次（`run-3-uipi.txt`，留档）

第一次补跑（门控 v2）放行时前台为窗口化游戏（`小黑盒.exe`，rect=(552,250)-(2007,1158)，非全屏），但**全部注入失效**：热键 Pressed=0、路 A/B 鼠标计数 0、托盘点击 0、菜单未弹出；而探针自身 Timer、事件循环、退出流程全部正常。定位：**前台游戏进程以管理员权限运行**（复核：该进程 `OpenProcessToken` 被拒——elevated 的典型表现），非提升进程的 `SendInput`/`SetCursorPos` 被 **UIPI 静默丢弃**。据此为门控加第五条。此批次证明：**IconDock 若与 elevated 前台共存，热键唤出仍可用（RegisterHotKey 由系统投递，但注入验证无效）——探针的注入类测试在 elevated 前台下不可行，必须规避。**

## 补跑结果：两次完整运行，逐项一致（run-3.txt / run-4.txt）

门控放行记录：
- run-3：`[gate] 五项条件连续满足 45 秒，通过门控（放行时前台类名=Shell_TrayWnd，全屏=false，提升=false)`；`[t=0 ms] 放行时前台窗口: 类名=Shell_TrayWnd 全屏=false 提升=false`
- run-4：`[gate] ... 通过门控（放行时前台类名=Progman，全屏=false，提升=false)`；`[t=0 ms] 放行时前台窗口: 类名=Progman 全屏=false 提升=false`
- 门控 v3 的全屏拦截与 elevated 拦截在等待期均有真实触发证据：run-3 门控日志出现 7 次 `[gate] 重置空闲计时: 前台全屏窗口（类名 waApplication Window）`；run-3(v3) 等待期持续出现 `[gate] 重置空闲计时: 前台进程为提升权限（类名 Chrome_WidgetWin_1），UIPI 会丢弃注入`

### 项 5 失焦隐藏：PASS（两次一致）
- run-3：`[t= 9282 ms] Timer：SetForegroundWindow(面板) = true` → `[t= 9282 ms] winit WindowEvent::Focused(true)` → `[t= 9330 ms] 项5 前台确认（GetForegroundWindow==面板HWND）=true` → `[t=10130 ms] 项5 已 SetForegroundWindow(GetShellWindow()) 把前台让给桌面` → **`[t=10131 ms] winit WindowEvent::Focused(false) #1 → hide()`**（让出后 1 ms 触发）→ `[t=10931 ms] 项5 FOCUS_LOST=1 FOCUS_GAINED=1 IsWindowVisible=false 进程仍在运行`
- run-4：同链路，`[t= 9318 ms] SetForegroundWindow(面板) = true`、`Focused(true)`、`[t= 9367 ms] 前台确认=true`、`[t=10168 ms] Focused(false) #1 → hide()`、`[t=10967 ms] FOCUS_LOST=1 FOCUS_GAINED=1 IsWindowVisible=false`
- 结论：**show 后必须显式 SetForegroundWindow 才能拿到前台**（返回 true、Focused(true) 计数 1、GetForegroundWindow==面板）；随后让前台给桌面，Focused(false) 立即触发并 hide，窗口不可见、进程仍运行——失焦隐藏机制完整可用，前提是方案自己负责把面板设为前台

### 项 3 右键菜单：PASS（两次一致，按截图约束用 #32768 窗口证据，未截屏）
- run-3：`[t= 7975 ms] 已模拟右键单击托盘图标中心 (2095,1420)` → `[t= 8275 ms] 菜单窗口(#32768, 本进程) 数量=1 rect=(2095,1322)-(2217,1420)` → `[t= 8275 ms] 菜单中心命中本进程 #32768 窗口（未被遮挡）= true` → `[t= 8406 ms] 已发送 Esc` → `[t= 9207 ms] Esc 后菜单窗口(#32768, 本进程) 数量=0（预期 0）`
- run-4：同链路（数量 1 → rect 相同 → 命中 true → Esc 后 0）
- 结论：右键单击托盘图标弹出原生菜单（muda/TrackPopupMenu），菜单窗口存在、位于图标上方、未被遮挡，Esc 关闭后销毁。截图约束已执行（两次运行均无任何截屏调用）

### 项 2 模拟左键单击托盘图标：PASS（两次一致）
- run-3：`[t= 6537 ms] 已模拟左键单击托盘图标中心 (2095,1420)` → **`[t= 6538 ms] 托盘 clicked 回调 #1`**（1 ms 触发）→ `[t= 7437 ms] 项2 TRAY_CLICKED = 1`
- run-4：`[t= 6574 ms] 托盘 clicked 回调 #1` → `TRAY_CLICKED = 1`
- 结论：首轮未验证的"模拟点击触发 SystemTrayIcon.clicked"在干净前台（非全屏、非 elevated）下 1 ms 内触发，两次一致

### 其余项在补跑中同步复核（两次均与 run-1 一致）
- 项 1 常驻：`[t= 5097 ms / 5135 ms] 项1 存活检查` 通过，退出码 0
- 项 2 图标矩形：两次均为 `left=2083 top=1400 right=2107 bottom=1440（24x40）`
- 项 4 热键：Pressed #1 → invoke_from_event_loop → Timer show → `SetForegroundWindow(面板)=true` → `IsWindowVisible=true`，Released #1
- 项 6 路 A：`exstyle=0x40118 WS_EX_TRANSPARENT=false`，`entered #1`，EDGE_A_ENTER=1
- 项 6 路 B：wndproc 收到 WM_MOUSEMOVE，EDGE_B_MOUSEMOVE=29（两次巧合相同）
- 项 7：`Ctrl+Alt+Delete 注册被拒绝: AlreadyRegistered(...)`，两次一致
- 项 8：两次均 `UnregisterHotKey 成功`；run-4 成功注册了与 run-3 相同的 `ctrl+alt+shift+F9`——**首轮缺失的"第二次注册同一热键成功"证据补齐，PASS**

### 门控 v3 行为验证
- run-3 期间前台 elevated 窗口持续存在时，门控不放行并打印重置原因（多条 `前台进程为提升权限...UIPI 会丢弃注入`），直至用户切换前台后放行——拦截有效
- run-3 门控日志曾出现 7 次全屏拦截（`waApplication Window`），拦截有效
- run-3→run-4 相邻两次运行：run-4 重新注册同一热键成功，证明 run-3 退出已释放热键

## 补跑结论汇总表

| 项 | 首轮结论 | 补跑结论（run-3 + run-4 一致） |
| --- | --- | --- |
| 1 常驻 | PASS | PASS |
| 2 托盘存在 | PASS | PASS + 模拟点击触发 clicked=PASS |
| 3 右键菜单 | 未验证 | PASS（#32768 窗口证据，未截屏） |
| 4 全局热键 | PASS | PASS |
| 5 失焦隐藏 | 未验证 | PASS（需显式 SetForegroundWindow） |
| 6 边缘热区 | A/B 均 PASS | A/B 均 PASS |
| 7 热键占用 | PASS | PASS |
| 8 清理二次注册 | 部分验证 | PASS |

**给 IconDock 的两条工程结论**：
1. 唤出面板 = `show()` + `SetForegroundWindow(面板)`（收 WM_HOTKEY 后有前台权限）；失焦隐藏直接依赖前一步拿到的焦点
2. 若用户前台是管理员权限程序，本进程（非提升）无法用 SendInput/SetCursorPos 做任何自动化（UIPI 丢弃），但 RegisterHotKey 热键本身仍由系统投递；自动化测试与门控都应规避 elevated 前台

## 补跑运行文件

- `run-3.txt`（门控 v3，完整成功）、`run-4.txt`（完整成功）、`run-3-uipi.txt`（elevated 前台失败批次留档）、`run-2.txt`/`run-2-blocked.txt`（首轮 BLOCKED 记录）
- 运行段时长：run-3 约 12.5 秒、run-4 约 12.6 秒（均 < 25 秒上限），两次退出码均为 0，鼠标均移回起点
- 探针代码：`probe\src\main.rs`（门控 v3：`wait_user_idle`；五条件见上文）
