# G2 观感与资源占用探针：运行说明

## 这是什么

一个 Windows 桌面探针，测量 IconDock 式面板窗口（Slint 1.19.1 + winit + femtovg，
无边框、置顶、透明、圆角、720x520 居中，内含 200 条目分页网格）在 Windows 11 上的
观感（Mica/Acrylic/DWM 暗模式、圆角外透明）与资源占用（工作集/私有字节/CPU 时间/唤出延迟）。

- 探针项目：`probe\`（`src/main.rs` 单文件 + `ui/app.slint`）
- 产物：`probe\target\release\g2probe.exe`
- 运行结果见 [`../../g2-visual-perf-report.md`](../../g2-visual-perf-report.md)。本目录是 2026-12-23 从临时目录搬进仓库的源码副本，不含编译产物与截图。

## 怎么运行

前提：本机装有 MSVC 2022 Build Tools（D:\BuildTools）；cargo 不在 PATH，用完整路径。
在仓库根目录开始，进入 `probe\`（PNG 与日志落在当前目录）：

```bash
cd docs/verification/spikes/g2-visual-perf/probe
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release   # 如需重新编译
./target/release/g2probe.exe > run-full.txt 2>&1
```

软件渲染对照（另开一次运行）：

```bash
./target/release/g2probe.exe --software > run-sw.txt 2>&1
```

### 门控行为（运行前必读）

探针启动后先不创建任何窗口，进入门控等待，**四个条件连续满足 45 秒**才放行：

1. 键鼠连续空闲 ≥ 45 秒（GetLastInputInfo）；
2. 前台不是全屏窗口（每 2 秒查 GetForegroundWindow 的矩形是否与所在显示器矩形相等，
   排除桌面 GetShellWindow/GetDesktopWindow、任务栏 Shell_TrayWnd、Progman）；
3. 手柄 0..3 无输入（每 2 秒 XInputGetState，dwPacketNumber 变化即打断）；
4. 等待上限 60 分钟，超时打印 `BLOCKED: user active`、退出码 3，不显示任何东西。

**用户正在使用电脑时启动它会一直等**，前台全屏游戏同理（会不断重置计时）。
放行时把当时前台窗口的类名打印进日志。运行阶段（含 --software）总时长上限 120 秒，
到点自动收尾退出。过程会用 SendInput 移动/点击鼠标（拖动与缩放测试），结束前移回起点。

### 运行时长预期

- 默认（femtovg）模式：约 65~70 秒（30 秒隐藏静置 + 各背景 1.5 秒稳定期 + 8.5 秒显示态 +
  5 次延迟约 8.5 秒 + 拖动缩放约 3 秒 + 再次隐藏 10 秒）。
- `--software` 模式：约 35 秒（30 秒隐藏静置 + 一次 NONE 截图）。

## 每次运行产生什么文件（都在运行时的工作目录，即 probe\ 下）

| 文件 | 产生条件 | 内容 |
| --- | --- | --- |
| `mica.png` | 默认模式步骤 2 | 面板矩形外扩 4px，背景 DWMSBT_MAINWINDOW（Mica） |
| `acrylic.png` | 默认模式步骤 4a | 背景 DWMSBT_TRANSIENTWINDOW（Acrylic） |
| `none.png` | 默认模式步骤 4b | 背景 DWMSBT_NONE（无 DWM 背景） |
| `mica-dark.png` | 默认模式步骤 5 | IMMERSIVE_DARK_MODE=1 + Mica |
| `sw.png` | `--software` 模式 | SLINT_BACKEND=winit-software + DWMSBT_NONE |
| `run-*.txt` | 运行者重定向 | 带时间戳的逐步输出 + 末尾汇总 |

截图有约束：只截探针自己窗口矩形外扩 4px（clamp 进屏幕，只为看清圆角边缘），且截图前确认
前台非全屏，全屏时跳过并在日志记录。每张 PNG 会读窗口四角外侧 2px 与标题条中心的像素，
自动判断圆角外是否透出背景。

## 怎么读结果（run-*.txt）

1. **门控段**：`[gate]` 行确认四条件计时；放行后第一行给出前台窗口类名与鼠标起点。
2. **步骤 1**：`[步骤1] 隐藏态静置 30 秒，CPU 时间增量 X 秒` + 隐藏态工作集/私有字节。
   CPU 增量越接近 0，说明隐藏态开销越小（femtovg 隐藏时不重绘，理想应 < 0.1 秒）。
3. **步骤 2~5**：每张 PNG 的行里打印四角颜色（`#rrggbb`）与标题条中心参考色、
   四角与面板色的距离，以及自动结论：距离明显 → 圆角外透出背景（窗口透明生效）；
   距离不明显 → 不透明（预期软件渲染模式下如此）。四个 PNG 之间对比可见 Mica/Acrylic/NONE/
   Mica-dark 的实际观感差异。
4. **步骤 3**：显示态内存样本。与隐藏态相减即"面板常驻显隐的内存代价"。
5. **步骤 6**：5 次唤出延迟（us），打印中位数与最大值。这是 show() → 首帧
   RedrawRequested 的间隔（QueryPerformanceCounter 测量）。
6. **步骤 7**：拖动前后 position（预期位移 ≈ +100,0）、缩放前后 size（预期 ≈ +50,+50）。
   验证 WindowMoveArea 与 resize-border-width 真实可用。
7. **步骤 8**：再次隐藏态内存样本。与第一次隐藏态对比可看出显隐一轮后内存是否回落。
8. **末尾汇总**：三态内存表（0 = 未测量，软件模式只有隐藏态）、CPU 增量、延迟列表。

## 已知注意点

- 门控放行时用户多半已空闲，前台是桌面；探针进程属"后台进程"，SetForegroundWindow
  可能被系统拒绝，探针会轻点 ALT 解锁重试一次并打印是否拿到前台。没拿到前台时截图仍会拍，
  但 DWM 效果与像素判断的可信度下降，需结合图人工确认。
- 面板初始位置在屏幕正中，步骤 7 拖动后窗口会偏移，之后的运行步骤不再截图，互不影响。
- 探针是常驻托盘设计：即便面板隐藏，事件循环也在跑；结束由 driver 置 quit flag，进程自动退出。
