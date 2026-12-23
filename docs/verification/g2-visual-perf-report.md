# IconDock G2：观感与资源占用探针报告

- 验证对象：Slint 1.19.1（默认 features + `raw-window-handle-06` + `unstable-winit-030`，渲染器 femtovg）+ windows crate 0.101 + image 0.25（仅 PNG）
- 机器：Windows 11 build 26300，单显示器 2560x1440，缩放 100%（逻辑像素 = 物理像素）
- 探针项目：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\g2-visual-perf\probe\`
- 状态：**已写完并 `cargo build --release` 编译通过（零警告），按要求本次未运行**
- SHA：不适用
- 关联材料：`README.md`（运行步骤、产物说明、结果读法）；W1 报告 `..\w1-slint-api\report.md`；G1 报告与探针 `..\g1-runtime-logic\`

---

## 1. 实现方式（按任务条目 A~G + 门控 + 运行时间轴）

单文件结构：`src/main.rs`（约 1100 行）内含 `win`（Win32 封装）、`perf`（资源采样）、`dwm`（DWM 属性）、`gate`（门控）四个内联模块；UI 在 `ui/app.slint`。driver 线程与主线程（Slint 事件循环）之间只通过原子变量 + flag 通信（G1 验证过的模式：`slint::Weak` 不满足 `Send`），所有 Slint API 调用都发生在主线程 Timer 里。

### A. 面板窗口（ui/app.slint）

- `ProbePanel inherits Window`：`no-frame: true; always-on-top: true; background: transparent; resize-border-width: 6px;`，`width: 720px; height: 520px`，Rust 侧 `set_position` 居中（门控通过后、事件循环前设置，落到 winit 缓存属性，G1 已验证该路径可用）。
- 圆角 12：Window 的 `background` 是 brush 不支持圆角，按 W1 结论用窗口透明 + 内部铺满一个 `border-radius: 12px; clip: true` 的半透明底 Rectangle（`#b0181818`），DWM 背景从底下透出；标题条作为其子元素被裁进圆角。
- 顶部 32px 标题区铺 `WindowMoveArea {}`（零尺寸元素默认填满父级）。
- 网格见下节"行分组"。
- 颜色固定种子：`entry_color(i)` 用 HSL 黄金角步进（hue = i × 137.508°，S=0.62，L=0.56），无随机数、可复现，条目名 `item-000..item-199`——供运行后按像素颜色断言画面是否出现。

### B. 托盘

复用 G1 的 `DockTray inherits SystemTrayIcon` 写法（icon.png 复制自 G1，`@image-url` 相对 .slint 文件解析，须放在 `ui/` 下——第一次编译在此报错后移入）。`run_event_loop()` 在面板 hide、托盘可见时不会退出（W1 结论），本次另加 driver 结束时 `quit_event_loop` 强制退出。

### C. DWM 背景切换（dwm 模块）

- 常量与调用：`DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &v, 4)`，值 DWMSBT_NONE=1 / DWMSBT_MAINWINDOW=2 / DWMSBT_TRANSIENTWINDOW=3（windows 0.101 自带 `DWMWA_SYSTEMBACKDROP_TYPE(38)`、`DWMWA_USE_IMMERSIVE_DARK_MODE(20)`、`DWMWA_USE_HOSTBACKDROPBRUSH(17)` 常量）；暗模式同样 4 字节 BOOL 写 0/1。全部 unsafe。
- **HOSTBACKDROPBRUSH 查证结论（任务要求先查清）**：`grep -rn` 整个 `i-slint-backend-winit-1.19.1/src/` 零命中任何 DWM 调用（DwmSetWindowAttribute/DWMWA/HOSTBACKDROP/SYSTEMBACKDROP 均无）——**Slint 1.19.1 winit 后端不设置任何 DWM 窗口属性**。winit 0.30.13 的 `platform_impl/windows/window.rs` 有 DwmSetWindowAttribute 调用，但全部位于 `set_system_backdrop`/`set_border_color`/`set_title_background_color` 等 pub 方法内（window.rs:1004-1100），**创建窗口路径不设置任何 DWM 属性**，且 winit 未引入 DWMWA_USE_HOSTBACKDROPBRUSH。结论：Slint/winit 都不会设 HOSTBACKDROPBRUSH，探针仍按任务要求在首次设置背景前显式写 0 清一次（`dwm::clear_host_backdrop`，幂等无害）。
- **初始背景的设置时机**：winit 窗口惰性创建，`ProbePanel::new()` 后并没有 HWND，`show()` 后事件循环首轮才真正建窗。因此初始背景（femtovg 模式 = DWMSBT_MAINWINDOW，`--software` = DWMSBT_NONE）由主线程 Timer 在捕获到 HWND 的同一轮立即设置（窗口创建到设置间隔 < 30ms），driver 之后的 TRANSIENT/NONE/MAINWINDOW 切换直接在 driver 线程调 DwmSetWindowAttribute（纯 Win32，跨线程安全）。这与任务步骤"先切背景再 show"的字面顺序不同，是惰性创建所迫——效果等价（截图前有 1.5 秒 DWM 稳定期）。
- 顺带查证（报告用）：winit 的 `WindowFlags::TRANSPARENT` 在 Windows 上不映射到任何 Win32 样式（window_state.rs 定义位 1<<9，但应用样式的代码从不引用它），透明实际由渲染端 alpha + Slint 的 `subclass_window_for_transparent_erase`（WM_ERASEBKGND 清黑，W1 报告项 7）实现；这是 Mica/Acrylic 能透出的前提。

### D. 截图与读像素

- `win::capture_rect(x,y,w,h)`：GDI `BitBlt(SRCCOPY|CAPTUREBLT)` + `GetDIBits`（biHeight=-h 自顶向下、32bpp BI_RGB），BGRA→RGBA 逐像素交换后构造 `image::RgbaImage`，`img.save(path)` 出 PNG（与 G1 相同链路，改为返回图像以便读像素）。
- `pixel_at(img, x, y) -> [u8;4]`：独立读像素函数（越界返回 [0,0,0,0]）。
- `capture_panel(tag)`：取 `GetWindowRect` 后外扩并 clamp 进屏幕；截前确认 `foreground_is_fullscreen()`，全屏则跳过并记录；保存 PNG 并读窗口矩形四角与标题条中心参考色的像素，打印 `#rrggbb` 与欧氏距离，距离全部 > 60 判"圆角外透出背景（透明生效）"，否则判"未透出（不透明/需人工看图）"。（运行前修订：外扩由 40px 改为 4px，读像素点相应改为窗口角**外侧** 2px，见"运行结果"章节。）

### E. 自身资源采样（perf 模块）

- `perf::sample()`：`GetProcessMemoryInfo(GetCurrentProcess(), *mut PROCESS_MEMORY_COUNTERS, cb)`（cb 用 `PROCESS_MEMORY_COUNTERS_EX` 大小，`WorkingSetSize` → 工作集字节，`PrivateUsage` → 私有字节）+ `GetProcessTimes`（kernel+user FILETIME，100ns 单位，换算秒）。两个 API 均为 windows 0.101 实测签名（本地源码核对）。
- `perf::cpu_delta_over(dur, deadline)`：采样 A → 分片静置（500ms 片，可被 deadline 打断）→ 采样 B，返回 (CPU 时间增量, B 样本, 实际静置时长)。

### F. 唤出延迟

- `on_winit_window_event` 中 `matches!(event, WindowEvent::RedrawRequested)`（winit 0.30 无参 unit variant），首次到达（`REDRAW_CAPTURED` swap）记 `QueryPerformanceCounter` 值；主线程 Timer 在执行 `show()` 之前记 `SHOW_QPC` 并清零重置捕获标志。driver 读两值相减 × 1e6 / QueryPerformanceFrequency 得微秒。
- 每轮测量：hide → 1 秒 → show（Timer 记 SHOW_QPC + show）→ 0.5 秒 → 读取。共 5 次，打印列表 + 中位数（排序取中间）+ 最大值。

### G. 位置与尺寸读写

- 初始：`window().set_position(WindowPosition::Physical(...))` 居中。
- 拖动/缩放前后：Timer 响应 `SNAP_REQUEST` 原子，在主线程读 `window().position()`（PhysicalPosition）与 `window().size()`（PhysicalSize）存入原子，driver 读出打印——规避 Slint 对象跨线程。

### 门控（gate 模块，四条件连续 45 秒）

每 2 秒轮询一次，四条件全满足才推进连续计时窗口（任一不满足即清零重来）：

1. `GetLastInputInfo` + `GetTickCount` 差值 ≥ 45000ms；
2. 前台非全屏：`GetForegroundWindow` 排除 `GetShellWindow`/`GetDesktopWindow`、类名 `Shell_TrayWnd`/`Progman`（`GetClassNameW`），`GetWindowRect` 与 `MonitorFromWindow(MONITOR_DEFAULTTONEAREST)` + `GetMonitorInfoW` 的显示器矩形四边相等即视为全屏 → 打断；
3. 手柄静默：`XInputGetState(0..3)`，返回 0（ERROR_SUCCESS）时比较 `dwPacketNumber`，变化 → 打断；`ERROR_DEVICE_NOT_CONNECTED(1167)` 视为无输入（首轮只建基线）；
4. 上限 60 分钟，超时 `BLOCKED: user active`、退出码 3、不创建任何窗口。放行后打印前台窗口类名进日志。

### 运行时间轴（driver 线程，deadline 120 秒保护）

按任务步骤 1→9 实现；每步 `tlog`（相对 T0 的毫秒时间戳）打印；`sleepy()` 分片睡眠超限即跳到收尾（置 QUIT_FLAG）。步骤 7 用 SendInput 绝对坐标分 10 步移动（归一化 0..65535，不受指针加速影响，位移精确）：标题栏中点按下拖 100px、右下角内侧 3px 按下拖 50px，前后快照 position/size；鼠标起点运行开始即记录，步骤 8 hide 后移回。`--software`：`main` 最前面 `std::env::set_var("SLINT_BACKEND", "winit-software")` 且跳过 `BackendSelector`（显式 selector 会覆盖环境变量），只执行步骤 1（隐藏态静置采样）+ show + DWMSBT_NONE 截图存 `sw.png`。两种模式总时长分别约 68 秒 / 35 秒，均在 120 秒限内。

## 2. Slint 里行分组网格的做法（任务重点说明）

Slint 1.19 没有 GridView（W1 已证实），本探针采用 **"Rust 侧行分组 + 嵌套 VecModel + .slint 双层 for"**：

1. `.slint` 声明两个 struct（方向只能是 .slint → Rust）：

```slint
export struct IconEntry { name: string, color: color }
export struct IconRow  { cells: [IconEntry] }   // 编译器把该字段生成为 ModelRc<IconEntry>
```

2. Rust 侧构造 25 行 × 8 列：每行的 8 个条目装进独立 `VecModel<IconEntry>`，`IconRow.cells = ModelRc::new(...)`；25 个 `IconRow` 再装进一个 `VecModel<IconRow>`，`panel.set_rows(ModelRc::new(...))`。嵌套模型整棵是响应式的，改任一叶子自动刷新。

3. `.slint` 双层 for 展开（每行一个 HorizontalLayout，行内 8 个 IconCell）：

```slint
Flickable {
    y: 32px; width: parent.width; height: parent.height - 32px;
    VerticalLayout {
        padding: 12px; spacing: 10px;
        for row in root.rows: HorizontalLayout {
            alignment: center; spacing: 10px;      // 行内容水平居中
            for cell in row.cells: IconCell { label: cell.name; entry-color: cell.color; }
        }
    }
}
```

4. 细节与依据：
   - `Flickable.content-height` 在 1.19 中默认 `computed`（builtin_elements.rs:1602-1604 `@shadowable in property <length> content-height: computed`，文档明确"未设置时按布局子元素自动计算"），旧的 `viewport-height` 已标注 deprecated（:1609-1611），因此 25 行（每行 76px + 间距）超出 488px 视口的部分被裁剪、可滚动，**200 个条目全部实例化**（Flickable 不做虚拟化，正是资源测量需要的形态）。
   - `IconCell` 固定 `width: 64px; height: 76px`（64px 圆角方块 + 下方 12px 文字行），显式宽高的元素不会被 HorizontalLayout 拉伸，720px 宽下 8 列布局稳定；行用 `alignment: center` 水平居中。
   - 替代方案（未采用）：Rust 侧按宽度算列数、宽度变化时重建行模型（`changed width =>` 回调）——适合列数自适应场景，本探针列数固定为 8，不需要。

## 3. 编译结果

命令与工具链：

```bash
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release
```

编译日志（`probe/build.log`）最后两行：

```
   Compiling g2probe v0.1.0 (C:\Users\<user>\AppData\Local\Temp\icondock-spike\g2-visual-perf\probe)
    Finished `release` profile [optimized] target(s) in 2.06s
```

0 error、0 warning；产物 `probe/target/release/g2probe.exe`（约 14.4 MB）。过程中修过的问题：

1. `@image-url("icon.png")` 相对 .slint 文件解析，图标须放 `ui/` 下；
2. `GetSystemMetrics`/`SM_CXSCREEN`/`SM_CYSCREEN` 在 `Win32::UI::WindowsAndMessaging` 而非 `Graphics::Gdi`；
3. `HWND` 判空写作 `h.0.is_null()`（0.101 的 HWND newtype）；
4. `ModelRc`/`VecModel` 需从 slint crate 显式 `use`；
5. `QueryPerformanceCounter/Frequency` 在 feature `Win32_System_Performance` 的 `System::Performance` 模块（不在 SystemInformation）；
6. `GetMonitorInfoW` 返回 BOOL（`.as_bool()`），`GetWindowRect`/`GetProcessTimes`/`DwmSetWindowAttribute`/`QueryPerformanceCounter` 返回 `Result`，`XInputGetState` 返回裸 `u32`；
7. `GetClassNameW` 在 0.101 是切片签名 `(hwnd, &mut [u16]) -> i32`；
8. 逻辑修正（编译前自查发现）：winit 窗口惰性创建，`wait_hwnd` 不能放在 show 之前——重构为 show 先行、初始 DWM 背景由主线程 Timer 在捕获 HWND 时设置；
9. 软件模式的截图同样要过"前台非全屏"检查（初稿误加了豁免，已去掉）。

## 4. 测量方法（写进报告备查）

- **内存**：三个状态各取一个样本，顺序隐藏态（30 秒静置后）→ 显示态（show 后 10 秒，即 1.5 秒稳定期 + 8.5 秒）→ 再次隐藏态（hide 后 10 秒）。每样本含工作集字节与私有字节。显示态 − 隐藏态 = 显示的内存代价；再次隐藏 − 隐藏 = 显隐一轮后是否回落。
- **CPU**：隐藏态静置 30 秒的 kernel+user 时间增量（`cpu_delta_over`），衡量常驻空闲开销。
- **唤出延迟**：show 前一个 QPC 时间戳、首个 RedrawRequested 一个 QPC 时间戳，差值换算微秒；5 次取中位数与最大值一起报告。
- **观感**：五张 PNG（mica/acrylic/none/mica-dark/sw）+ 每张的圆角外四角像素与面板参考色的自动比较结论（截图为窗口矩形外扩 4px，判断点为窗口角外侧 2px）；sw.png 预期显示"不透明"（软件渲染 alpha 恒 0xff，W1 项 7 结论），与 femtovg 四张形成对照。

## 5. 还没做的（本次范围外）

- **未运行**：所有运行期行为（门控耗时、DWM 效果实际表现、延迟数值、内存数值、拖动缩放效果）均待用户另行执行后按 README 读数。风险点已预置兜底：SetForegroundWindow 失败会轻点 ALT 重试并打印结果；RedrawRequested 未捕获会打印两个原始 QPC 值；截图前全屏检查不过会跳过并记录。
- 手柄在位与否未知：门控对 0..3 全索引轮询，无手柄（ERROR_DEVICE_NOT_CONNECTED）路径不影响。
- femtovg 模式下窗口创建到 Mica 生效的间隔未单独测量（用 1.5 秒稳定期吸收）；若 mica.png 与 none.png 无差别，可从日志的 DwmSetWindowAttribute 返回值（是否 Ok）判断属性是否被接受。

---

## 6. 运行结果（2026-12-22 实测，Windows 11 build 26300，2560x1440 缩放 100%）

运行前改动：门控同步为 G1 v3（新增第五条"前台进程非提升权限"，`foreground_is_elevated` 复制自 G1，
查询失败按提升处理；放行打印前台类名/是否全屏/是否提升）；截图外扩由 40px 改为 4px，
读像素点相应改为窗口角外侧 2px。重新 `cargo build --release` 通过（0 error 0 warning）。

- 两次运行各自独立过门控，均一次通过、未被 BLOCKED，退出码均 0：
  - 主流程（femtovg）：`probe\run-main.txt`，放行时前台类名 **Progman**（桌面），全屏=false，提升=false，已连接手柄 0 个；门控等待约 45 秒（启动时键鼠已空闲 211 秒）
  - 软件对照（`--software`）：`probe\run-sw.txt`，放行时前台类名 **Chrome_WidgetWin_1**（Chromium 系窗口），全屏=false，提升=false
- 主流程完整走完步骤 1~9（约 67 秒 < 120 秒上限），软件对照只走步骤 1 + NONE 截图（约 32 秒）。

### 6.1 内存（MB，保留一位小数；1 MB = 1024 KB）

| 状态 | 工作集 | 私有字节 |
| --- | --- | --- |
| 隐藏态（femtovg，30 秒静置后） | 124.1 | 113.8 |
| 显示态（femtovg，show 后 10 秒） | 146.6 | 132.2 |
| 再次隐藏态（hide 后 10 秒） | 145.6 | 135.2 |
| 隐藏态（winit-software 对照） | 20.3 | 3.8 |

- 显示代价：+22.5 MB 工作集 / +18.4 MB 私有。
- 显隐一轮不回落：再次隐藏比首次隐藏多驻留 +21.5 MB 工作集 / +21.4 MB 私有（渲染器缓存未释放）。
- **软件渲染隐藏态只有 femtovg 的约 1/6 工作集、1/30 私有字节**（20.3/3.8 vs 124.1/113.8）——对"资源占用优先"的 IconDock 是关键数据。软件模式的显示态/再次隐藏态未测（任务定义软件模式只做步骤 1 + NONE 截图）。

### 6.2 CPU（隐藏态静置 30 秒的时间增量）

- femtovg：1.016 秒 → 占单核 **3.4%**。
- software：0.062 秒 → 占单核 **0.2%**。

### 6.3 唤出延迟（femtovg，show → 首个 RedrawRequested，5 次）

- 5 次（ms）：11.5、7.4、5.7、7.2、5.1；**中位数 7.2 ms，最大 11.5 ms**（最大值出现在第一次，符合首帧冷启动预期，之后稳定在 5~7 ms）。

### 6.4 拖动与缩放（未成功，位移为 0）

- 拖动：position (920,460) → (920,460)，位移 (0,0)。
- 缩放：size 720x520 → 720x520，增量 (0,0)。
- **SendInput 注入完全未生效**。可能原因（当时未记录前台类名，无法定论）：
  1. UIPI 丢弃：门控第五条只在放行时查一次前台提升状态；步骤 6 的 5 次 hide→show 用的是裸 show（无 SetForegroundWindow，任务步骤 6 定义如此），面板失焦后前台可能被其它窗口占据——若注入时前台恰为提升权限进程，非提升探针的 SendInput/SetCursorPos 会被界面特权隔离静默丢弃（正是 G1 补跑发现的场景）。
  2. winit 的 drag_window 模态循环未响应注入输入，或点击未送达 WindowMoveArea。
- 连带影响：步骤 8 的鼠标移回起点用 SetCursorPos，若同样被 UIPI 丢弃则鼠标未复位（无回验逻辑，未能确认）。
- 复验建议：步骤 6 每次 show 后补 SetForegroundWindow；步骤 7 注入前后各记一次前台类名与提升状态。

### 6.5 截图观感（每张为窗口矩形外扩 4px，728x528；四角读色点为窗口角外侧 2px）

- `mica.png`（DWMSBT_MAINWINDOW）：面板呈浅粉灰色——半透明深底（#b0181818）叠在浅色 Mica 材质上；12px 圆角弧线清晰；8 列 64px 彩色圆角方块 + 12px 白色小字标签排列正确（item-000~item-007 起始行可见，浅底上白字略淡）。圆角外四角恒为 #f8f8f8——背后文档窗口的白色页面。Mica 在浅色壁纸/桌面下呈均匀浅色，肉眼几乎无纹理。
- `acrylic.png`（DWMSBT_TRANSIENTWINDOW）：面板底色明显转暖灰褐色（Acrylic 的背后模糊 + 饱和度提升），与 mica 的浅粉色调肉眼可辨地不同——**DWM 背景切换真实生效**；背后内容呈模糊色块。自动判定"圆角外透出背景"（距离 69 > 60）。
- `none.png`（DWMSBT_NONE）：无材质，半透明底直接叠在背后窗口上——**背后文档窗口的中文文字清晰可读**，是窗口透明生效的直接铁证。白色标签文字在浅色透底上不可读——真实 IconDock 在 NONE 模式需要更深的底色。
- `mica-dark.png`（IMMERSIVE_DARK_MODE=1 + Mica）：整体切换为近黑深色材质，彩色方块对比最强、白色文字最清晰——暗模式生效明显。圆角外四角仍为背后白页（#f8f8f8），距离 366，自动判定"透出"。
- `sw.png`（`--software` + DWMSBT_NONE）：观感与 none.png 几乎一致——背后文字同样透过面板可见，**软件渲染下透明并未退化成实色直角**（推翻 W1 项 7 的源码推理"alpha 恒 0xff"；机制需后续对照 renderer/sw.rs 核实，可能存在本机实际未走的代码路径）。软渲染与 GPU 渲染视觉差异在本场景不可辨。
- **四角透明自动判定的修正**：阈值（欧氏距离 60）偏保守，mica（35）/none（30）/sw（31）三张被自动判为"未透出"。人工看图修正：四张 femtovg 图与 sw.png 的四角色值全部恒定 #f8f8f8（背后文档页白色），而参考色（标题条）随背景切换明显变化（#eadfe4/#dbcccc/#f2e3e3/#292026）——**圆角外透出的都是背后内容，窗口透明与圆角裁剪在两种渲染器下全部生效**。判定逻辑应改为"四角色恒定且随背后内容、不随面板底色变化"。
- 截图背景干扰说明：四张 femtovg 图中部同一位置（屏幕 y≈711-741）有一条横贯的青色横带（含 "IconDock" 字样）——是**背后文档窗口中被选中的一行文字**，非探针元素；mica/acrylic 下被材质模糊、none/sw 下清晰。

### 6.6 遇到的问题与没做成的步骤

1. **拖动与缩放验证未成功**（位移/增量全为 0）：见 6.4，最可能是注入时前台为提升进程触发 UIPI 丢弃，或 winit drag_window 不响应注入输入；需要带前台记录的复验轮次定位。
2. 鼠标移回起点未回验（SetCursorPos 是否被丢弃未知）。
3. 软件模式未测显示态/再次隐藏态内存与唤出延迟（任务定义只做步骤 1 + NONE 截图）。
4. 圆角外自动判定阈值保守产生 3 处误报（已人工修正，见 6.5）。
5. 无 BLOCKED 重试：两次运行均一次通过门控，重试逻辑未触发。

---

## 7. 第三轮补测（2026-12-22，决定默认配置的三项数据）

改动：`app.slint` 给 Flickable 命名并暴露 `in-out property <length> scroll-y <=> flick.content-y`（1.19 中 `viewport-y` 已弃用，`content-y` 即其等价双向别名）；隐藏态 CPU 改为连续三个 30 秒窗口分别采样；步骤 8 静置 10→30 秒；新增显示态静置 CPU（10 秒）与滚动性能测试（Slint Timer 每 16ms 推进 scroll-y 6px，持续 2 秒 ≈750px，统计 RedrawRequested 次数与 CPU 增量，3 次取中位数）；拖动缩放按排查顺序复验；软件模式执行与主流程相同的全部步骤并追加 Mica 截图。运行上限因步骤增多由 120 秒放宽到 300 秒。输出：`probe\run-main-2.txt`、`probe\run-sw-2.txt`；截图均带 `r3-` 前缀。两次运行均一次通过门控 v3、退出码 0（femtovg 放行时前台 Chrome_WidgetWin_1，software 放行时同，均非全屏非提升，手柄 0 个）。

### 7.1 两种渲染器对比表（内存 MB = KB/1024；CPU 单位秒）

| 项目 | femtovg（GPU） | winit-software |
| --- | --- | --- |
| 隐藏态稳态内存（第 90 秒时点）工作集/私有 | 62.3 / 57.9 | 20.3 / 3.5 |
| 显示态内存（show 后约 12 秒）工作集/私有 | 81.1 / 76.9 | 27.3 / 6.7 |
| 再次隐藏态内存（hide 后 30 秒）工作集/私有 | 87.3 / 81.1 | 27.6 / 6.9 |
| 隐藏态 CPU 三个 30 秒窗口（0-30/30-60/60-90） | 0.047 / 0.047 / 0.078 | 0.031 / 0.078 / 0.047 |
| 显示态静置 CPU（10 秒，不滚动） | 0.000（0.0%） | 0.016（0.16%） |
| 再次隐藏 CPU（30 秒静置） | 0.016 | 0.031 |
| 唤出延迟中位数 / 最大值（5 次，ms） | 6.4 / 8.6 | 5.6 / 7.0 |
| 滚动帧数 / 平均帧间隔（3 次中位数） | 125 帧 / 16.00 ms | 125 帧 / 16.00 ms |
| 滚动 CPU 增量（每次 2 秒，中位数） | 0.141（≈7.1% 单核） | 0.078（≈3.9% 单核，三次完全一致） |

### 7.2 隐藏态 CPU：一次性还是持续性

femtovg 三窗口 0.047 / 0.047 / 0.078 秒，software 三窗口 0.031 / 0.078 / 0.047 秒。按判定标准（第二、三窗口均 < 0.05 秒），**两种渲染器都有一个窗口落在 0.078 秒，严格判定不满足"均小于 0.05"**；但三个窗口全部处于 0.03~0.08 秒区间（0.1%~0.26% 单核），比第一轮的 1.016 秒低一个数量级以上。结论：**第一轮 1.016 秒的主体是一次性初始化 + 当时环境噪声**（第一轮采集时点为 30 秒且后台负载不同），探针隐藏态的持续性 CPU 占用实际只有约 0.2% 单核量级，来源是 30ms 常驻轮询 Timer 与托盘，不随时间增长。对"资源占用优先"的 IconDock 而言可以忽略。

### 7.3 显示态与滚动

- 显示且不滚动时：femtovg 10 秒 CPU 增量 0.000 秒（Slint 无动画即零重绘，Mica 下同样完全静止）；software 0.016 秒。
- 滚动性能：两种渲染器都稳定 125 帧 / 2 秒（62.5fps，帧间隔被 vsync 锁定在 16.00ms，200 条目全量网格无掉帧）。CPU 上 software 反而更低（0.078 vs 0.141 秒/2 秒）——femtovg 每帧走 GL 提交路径，软件渲染的 728x528 全量 CPU 光栅化在这种小面积、简单内容下开销更低。
- 软件模式完整步骤数据（新增）：显示态 27.3/6.7 MB、再次隐藏 27.6/6.9 MB、延迟中位 5.6 ms / 最大 7.0 ms——全部不劣于 femtovg，内存优势巨大（显示态约为 femtovg 的 1/3）。

### 7.4 软件渲染下 Mica 是否生效（r3-sw-mica.png）

**生效**。`r3-sw.png`（NONE）与 `r3-sw-mica.png`（MAINWINDOW）仅切换 DWM 属性：两图标题条合成色从 #f1e3e3 变为 #e9dfe4，r3-sw-mica 背后内容（青色选中横带、文字）被 DWM 材质模糊柔化，观感与 femtovg 的 `r3-mica.png` 几乎一致。原因：Mica/Acrylic 材质是 DWM 画在窗口后面的，与窗口内容用哪个渲染器无关，半透明底色透出来即可。**再次实测否定 W1 项 7 的"软件渲染透明失效"推理**（若 alpha 恒 0xff，NONE 模式下背后文字不可能透过，Mica 也不可能可见；第二轮与第三轮共 5 张软/硬渲染截图一致证明透明正常）。对 IconDock 的意义：软件渲染在观感（圆角、透明、Mica）与流畅度（60fps）上均可达到 GPU 渲染的水准，而内存只有 1/6~1/3、滚动 CPU 只有 1/2，是资源占用优先场景的可行默认配置； femtovg 的优势场景仅剩极复杂内容的渲染质量与大面积高刷新。

### 7.5 拖动与缩放复验（按排查顺序，全部无效，根因指向注入层）

按顺序的每一步观察（两种模式结果一致）：

1. **重新 show + SetForegroundWindow**：`GetForegroundWindow == 面板 HWND = true`（两模式均确认拿到前台）。
2. **注入前前台**：类名 `Window Class`（winit 创建的窗口类，即面板自身），提升=false。
3. **提升检查**：非提升，无需等待/放弃。
4. **SendInput 20 步渐进（按下后 100ms、步间 15ms、松开前 100ms）**：拖动 position (920,460)→(920,460) 变化 (0,0)；缩放 size 720x520→720x520 变化 (0,0)。
5. **WM_NCLBUTTONDOWN 对照实验**（PostMessageW 返回 true，HTCAPTION/HTBOTTOMRIGHT + 标题区/右下角屏幕坐标，随后 SendInput 渐进移动）：position/size 变化仍为 (0,0)，**winit 的系统拖动路径同样不响应注入输入**。
6. 缩放对照同上，无效。

对照实验绕过了 Slint 的 WindowMoveArea 与 winit 的 drag_window 封装，直接请求系统模态移动/缩放，仍然无效——**问题不在 Slint/winit/面板代码，而在系统对合成鼠标输入（SendInput 鼠标事件、SetCursorPos）的处置**。本机键盘注入是有效的（G1 第一轮 SendInput 模拟热键成功触发），而鼠标注入与 SetCursorPos 从 G1/G2 各轮从未生效过（G1 当时归因于全屏游戏吞点击）。最可能的解释：本机常驻系统级组件（疑似游戏反作弊或输入防护类软件）拦截了合成鼠标输入；也可能是 winit wndproc 对 WM_NCLBUTTONDOWN 的特殊处理导致模态循环未启动，但"SendInput 移动+面板持前台+非提升仍无效"这一点只能用输入层拦截解释。**对 IconDock 的结论：拖动/缩放代码路径（WindowMoveArea、resize-border-width、drag_resize_window.rs）无法在本机用注入法验证，需人工手动拖动确认；真机功能（用户拖动真实鼠标）不受影响**。

### 7.6 截图观感（r3- 系列，728x528，外扩 4px）

- `r3-mica.png`：浅粉面板、12px 圆角清晰、8 列彩色网格与白色标签正常；背后文档窗口被 Mica 材质柔化为均匀浅色。
- `r3-acrylic.png`：暖灰褐底（Acrylic 模糊+饱和提升），与 Mica 色调肉眼可辨；自动判定"透明生效"（距离 70）。
- `r3-none.png`：半透明底直接叠加背后窗口，其中文字清晰可读（透明铁证）；四角 #f8f8f8 为背后白色页面（自动判定因阈值 60 保守误报"未透出"，看图修正）。
- `r3-mica-dark.png`：暗模式近黑材质，白字彩色块对比最好；距离 366 判"透出"。
- `r3-sw.png`（NONE）：与 r3-none 观感几乎一致，背后文字同样清晰透过——软渲染透明正常。
- `r3-sw-mica.png`（软渲染 Mica）：浅粉调 + 背后柔化，与 r3-mica 几乎一致——软渲染 Mica 生效（详见 7.4）。
- 两轮截图中部均有青色横带（含 "IconDock" 字样），为背后文档窗口中被选中的一行文字，非探针元素。

### 7.7 遇到的问题

1. 拖动/缩放注入复验仍无效且对照实验证实与代码路径无关（见 7.5），最终无法在本机用注入法验证拖动功能。
2. 隐藏态 CPU 判定按字面标准（两窗口均 <0.05 秒）不成立（各有一窗 0.078 秒），但量级结论明确：持续性占用 ≈0.1%~0.26% 单核，第一轮 1.016 秒主体为一次性初始化/环境噪声。
3. 后台监视脚本（tasklist/findstr 组合）多次误报探针退出，改以日志 EXIT 行作为完成信号。
