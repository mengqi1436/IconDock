// IconDock G2 观感与资源占用探针。
//
// 流程：四条件空闲门控（键鼠空闲 + 前台非全屏 + 手柄无输入，连续满足 45 秒；上限 60 分钟）
// → Slint 初始化 → 面板窗口（hide + 托盘 + 200 条目网格）→ driver 线程按时间轴测量：
//   1) 隐藏态静置 30 秒（CPU 增量）+ 内存样本
//   2) Mica（DWMSBT_MAINWINDOW）show + 前台确认 + 截图 mica.png + 圆角外像素判断
//   3) 8.5 秒后显示态内存样本
//   4) Acrylic（DWMSBT_TRANSIENTWINDOW）→ acrylic.png；DWMSBT_NONE → none.png
//   5) 暗模式 + Mica → mica-dark.png
//   6) 唤出延迟 5 次（show QPC → 首个 RedrawRequested QPC，中位数/最大值）
//   7) SendInput 拖动标题栏 100px / 右下角缩放 50px，前后读写 position()/size()
//   8) 再次隐藏 10 秒 + 内存样本
//   9) 退出
// 运行阶段总时长上限 120 秒。--software：启动前设 SLINT_BACKEND=winit-software，
// 只执行步骤 1 和背景 DWMSBT_NONE 的截图（保存 sw.png）。
// 门控失败打印 "BLOCKED: user active"，退出码 3，不显示任何窗口。

use slint::{ModelRc, VecModel};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

slint::include_modules!();

// ---------------------------------------------------------------------------
// 共享状态（driver 线程与主线程之间只走原子 + flag，Slint 对象只在主线程碰）
// ---------------------------------------------------------------------------
static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static SHOW_FLAG: AtomicBool = AtomicBool::new(false);
static HIDE_FLAG: AtomicBool = AtomicBool::new(false);
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
// 快照请求：1=拖动前 position，2=拖动后 position，3=缩放前 size，4=缩放后 size
static SNAP_REQUEST: AtomicU32 = AtomicU32::new(0);
static SNAP_A: AtomicI32 = AtomicI32::new(0);
static SNAP_B: AtomicI32 = AtomicI32::new(0);
// 唤出延迟：show 前 QPC（主线程 Timer 在 show() 之前写入）与首个 RedrawRequested QPC
static SHOW_QPC: AtomicU64 = AtomicU64::new(0);
static REDRAW_QPC: AtomicU64 = AtomicU64::new(0);
static REDRAW_CAPTURED: AtomicBool = AtomicBool::new(false);
// RedrawRequested 总计数（滚动性能测试用，滚动前清零）
static REDRAW_COUNT: AtomicU32 = AtomicU32::new(0);
// 滚动测试命令：1=开始（清零位置并启动 16ms 推进 Timer），2=停止并销毁 Timer
static SCROLL_CMD: AtomicU32 = AtomicU32::new(0);
static SCROLL_ACTIVE: AtomicBool = AtomicBool::new(false);
static SCROLL_STEPS: AtomicU32 = AtomicU32::new(0);
// 软件渲染模式标记（供日志）
static SOFTWARE_MODE: AtomicBool = AtomicBool::new(false);

static T0: OnceLock<Instant> = OnceLock::new();
static QPC_FREQ: OnceLock<u64> = OnceLock::new();
// 滚动推进 Timer 必须在主线程（Slint 事件循环线程）创建与销毁，thread_local 承载
thread_local! {
    static SCROLL_TIMER: std::cell::RefCell<Option<slint::Timer>> = const { std::cell::RefCell::new(None) };
}

/// 测量结果汇总（driver 填写，事件循环退出后 main 统一打印）。
#[derive(Default)]
struct Results {
    hidden_ws: u64,
    hidden_priv: u64,
    shown_ws: u64,
    shown_priv: u64,
    hidden2_ws: u64,
    hidden2_priv: u64,
    // 隐藏态三个连续 30 秒窗口的 CPU 增量（0-30 / 30-60 / 60-90 秒）
    hidden_cpu: [f64; 3],
    // 再次隐藏态 30 秒静置的 CPU 增量
    hidden2_cpu_s: f64,
    // 显示态静置 10 秒的 CPU 增量（面板显示、不滚动）
    shown_idle_cpu_s: f64,
    delays_us: Vec<u64>,
    // 滚动测试 3 轮：（帧数, 平均帧间隔 ms, CPU 增量秒）
    scroll: Vec<(u32, f64, f64)>,
}
static RESULTS: Mutex<Option<Results>> = Mutex::new(None);

fn save_results(f: impl FnOnce(&mut Results)) {
    if let Ok(mut slot) = RESULTS.lock() {
        if slot.is_none() {
            *slot = Some(Results::default());
        }
        if let Some(r) = slot.as_mut() {
            f(r);
        }
    }
}

fn tlog(msg: &str) {
    let t = T0.get().map(|t| t.elapsed().as_millis()).unwrap_or(0);
    println!("[t={:>6} ms] {}", t, msg);
}

fn qpc_now() -> u64 {
    let mut v: i64 = 0;
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceCounter(&mut v);
    }
    v as u64
}

fn qpc_freq() -> u64 {
    *QPC_FREQ.get_or_init(|| {
        let mut f: i64 = 1;
        unsafe {
            let _ = windows::Win32::System::Performance::QueryPerformanceFrequency(&mut f);
        }
        f.max(1) as u64
    })
}

fn qpc_delta_us(from: u64, to: u64) -> u64 {
    if to > from {
        (to - from) * 1_000_000 / qpc_freq()
    } else {
        0
    }
}

// ---------------------------------------------------------------------------
// Win32 封装
// ---------------------------------------------------------------------------
mod win {
    use image::RgbaImage;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, SRCCOPY,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_KEYUP, LASTINPUTINFO, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
        GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, SetCursorPos, SetForegroundWindow,
        SM_CXSCREEN, SM_CYSCREEN,
    };

    /// 用户空闲毫秒数（自最后一次键鼠输入）。
    pub fn user_idle_ms() -> Option<u32> {
        unsafe {
            let mut info = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if GetLastInputInfo(&mut info).as_bool() {
                Some(GetTickCount().wrapping_sub(info.dwTime))
            } else {
                None
            }
        }
    }

    pub fn screen_size() -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn set_cursor(x: i32, y: i32) {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
    }

    fn send_mouse(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, dx: i32, dy: i32) {
        unsafe {
            let inp = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        mouseData: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn mouse_left(down: bool) {
        if down {
            send_mouse(MOUSEEVENTF_LEFTDOWN, 0, 0);
        } else {
            send_mouse(MOUSEEVENTF_LEFTUP, 0, 0);
        }
    }

    /// 绝对坐标移动（归一化 0..65535，不受指针速度/加速影响，保证位移精确）。
    pub fn mouse_move_abs(x: i32, y: i32) {
        let (sw, sh) = screen_size();
        let nx = ((x.max(0) as i64) * 65535 / (sw - 1).max(1) as i64) as i32;
        let ny = ((y.max(0) as i64) * 65535 / (sh - 1).max(1) as i64) as i32;
        send_mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, nx, ny);
    }

    /// 从 start 按下左键拖到 target，分 steps 步渐进走完（第三轮时序：按下后先停 100ms，
    /// 每步间隔 15ms，移动完再停 100ms 松开）。
    pub fn drag_to(start: (i32, i32), target: (i32, i32), steps: usize) {
        set_cursor(start.0, start.1);
        std::thread::sleep(Duration::from_millis(120));
        mouse_left(true);
        std::thread::sleep(Duration::from_millis(100));
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let x = start.0 + ((target.0 - start.0) as f64 * t) as i32;
            let y = start.1 + ((target.1 - start.1) as f64 * t) as i32;
            mouse_move_abs(x, y);
            std::thread::sleep(Duration::from_millis(15));
        }
        std::thread::sleep(Duration::from_millis(100));
        mouse_left(false);
        std::thread::sleep(Duration::from_millis(200));
    }

    /// PostMessage WM_NCLBUTTONDOWN 直接触发窗口的系统拖动/缩放模态循环
    ///（对照实验：绕过 Slint/WindowMoveArea/winit drag_window 路径）。
    /// ht：HTCAPTION(2) 拖动、HTBOTTOMRIGHT(17) 右下角缩放；x,y 为标题区/角落的屏幕坐标。
    pub fn post_nc_lbutton_down(hwnd: isize, ht: isize, x: i32, y: i32) -> bool {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HTBOTTOMRIGHT, HTCAPTION, WM_NCLBUTTONDOWN};
        unsafe {
            let lp = (((y as i32 as u32) & 0xFFFF) << 16) | ((x as u32) & 0xFFFF);
            let code: u32 = match ht {
                2 => HTCAPTION,
                _ => HTBOTTOMRIGHT,
            };
            PostMessageW(
                Some(HWND(hwnd as _)),
                WM_NCLBUTTONDOWN,
                WPARAM(code as usize),
                LPARAM(lp as isize),
            )
            .is_ok()
        }
    }

    /// 仅注入鼠标左键按下/松开（配合 PostMessage 模态循环用：循环已启动，只需移动+松开）。
    pub fn send_move_and_release(start: (i32, i32), target: (i32, i32), steps: usize) {
        std::thread::sleep(Duration::from_millis(100));
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let x = start.0 + ((target.0 - start.0) as f64 * t) as i32;
            let y = start.1 + ((target.1 - start.1) as f64 * t) as i32;
            mouse_move_abs(x, y);
            std::thread::sleep(Duration::from_millis(15));
        }
        std::thread::sleep(Duration::from_millis(100));
        mouse_left(false);
    }

    /// 轻点 ALT：解除前台锁定，给 SetForegroundWindow 放行。
    pub fn tap_alt() {
        unsafe {
            let mk = |down: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_MENU,
                        dwFlags: if down { Default::default() } else { KEYEVENTF_KEYUP },
                        ..Default::default()
                    },
                },
            };
            SendInput(&[mk(true)], std::mem::size_of::<INPUT>() as i32);
            std::thread::sleep(Duration::from_millis(30));
            SendInput(&[mk(false)], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn foreground_hwnd() -> isize {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() { 0 } else { h.0 as isize }
        }
    }

    pub fn window_class_name(hwnd: isize) -> String {
        if hwnd == 0 {
            return String::new();
        }
        unsafe {
            let mut buf = [0u16; 96];
            let n = GetClassNameW(HWND(hwnd as _), &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    /// 前台窗口类名（G1 v3 形态，空前台返回 None）。
    pub fn foreground_classname() -> Option<String> {
        let h = foreground_hwnd();
        if h == 0 {
            None
        } else {
            Some(window_class_name(h))
        }
    }

    /// 建立手柄基线：记录 0..3 号手柄当前的 dwPacketNumber，返回已连接手柄数。
    pub fn xinput_baseline(base: &mut [u32; 4]) -> usize {
        use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
        let mut connected = 0;
        for (i, slot) in base.iter_mut().enumerate() {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i as u32, &mut st) };
            if err == 0 {
                *slot = st.dwPacketNumber;
                connected += 1;
            } else {
                *slot = 0;
            }
        }
        connected
    }

    /// 检查手柄是否有新输入（dwPacketNumber 变化）。有则更新基线并返回 Some(手柄序号)。
    pub fn xinput_changed(base: &mut [u32; 4]) -> Option<usize> {
        use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
        for i in 0..4u32 {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i, &mut st) };
            if err == 0 && st.dwPacketNumber != base[i as usize] {
                base[i as usize] = st.dwPacketNumber;
                return Some(i as usize);
            }
        }
        None
    }

    /// 前台进程是否以提升（管理员）权限运行。
    /// 复制自 G1 探针（UIPI 会静默丢弃非提升进程发出的 SendInput/SetCursorPos）。
    /// 查不到 token/进程时保守地按 true 处理。
    pub fn foreground_is_elevated() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let ph = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(p) => p,
                Err(_) => return true,
            };
            let mut tok = HANDLE::default();
            if OpenProcessToken(ph, TOKEN_QUERY, &mut tok).is_err() {
                let _ = CloseHandle(ph);
                return true;
            }
            let mut elev: i32 = 0;
            let mut ret: u32 = 0;
            let ok = GetTokenInformation(
                tok,
                TokenElevation,
                Some(&mut elev as *mut i32 as _),
                std::mem::size_of::<i32>() as u32,
                &mut ret,
            )
            .is_ok();
            let _ = CloseHandle(tok);
            let _ = CloseHandle(ph);
            !ok || elev != 0
        }
    }

    pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        if hwnd == 0 {
            return None;
        }
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(HWND(hwnd as _), &mut r).ok()?;
            Some((r.left, r.top, r.right, r.bottom))
        }
    }

    /// 前台是否为全屏窗口（G1 命名 foreground_is_fullscreen）。
    /// 排除 shell 桌面/任务栏/Progman；窗口矩形与其所在显示器矩形完全相等即视为全屏。
    pub fn foreground_is_fullscreen() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            if h == GetShellWindow() || h == GetDesktopWindow() {
                return false;
            }
            let mut buf = [0u16; 96];
            let n = GetClassNameW(h, &mut buf);
            let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if cls == "Shell_TrayWnd" || cls == "Progman" {
                return false;
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err() {
                return false;
            }
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO::default();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return false;
            }
            let m = mi.rcMonitor;
            r.left == m.left && r.top == m.top && r.right == m.right && r.bottom == m.bottom
        }
    }

    pub fn set_foreground(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        unsafe { SetForegroundWindow(HWND(hwnd as _)).as_bool() }
    }

    pub fn foreground_is(hwnd: isize) -> bool {
        hwnd != 0 && foreground_hwnd() == hwnd
    }

    /// 尽力把 hwnd 提为前台：先直接设，失败则轻点 ALT 解锁再试一次。
    pub fn force_foreground(hwnd: isize) -> bool {
        if set_foreground(hwnd) && foreground_is(hwnd) {
            return true;
        }
        tap_alt();
        std::thread::sleep(Duration::from_millis(60));
        let _ = set_foreground(hwnd);
        std::thread::sleep(Duration::from_millis(120));
        foreground_is(hwnd)
    }

    /// 截取屏幕指定矩形（GDI BitBlt + GetDIBits，BGRA→RGBA），返回 RGBA 图像。
    pub fn capture_rect(x: i32, y: i32, w: i32, h: i32) -> Result<RgbaImage, String> {
        unsafe {
            let hdc_screen = GetDC(None);
            let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
            let hbmp = CreateCompatibleBitmap(hdc_screen, w, h);
            let old = SelectObject(hdc_mem, hbmp.into());
            let blt = BitBlt(hdc_mem, 0, 0, w, h, Some(hdc_screen), x, y, SRCCOPY | CAPTUREBLT);
            let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // 负值 = 自顶向下行序
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let got = GetDIBits(
                hdc_mem,
                hbmp,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as _),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            SelectObject(hdc_mem, old);
            let _ = DeleteObject(hbmp.into());
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(None, hdc_screen);
            if blt.is_err() || got == 0 {
                return Err(format!("BitBlt/GetDIBits 失败 blt_err={:?} got={}", blt.is_err(), got));
            }
            for px in buf.chunks_exact_mut(4) {
                px.swap(0, 2); // BGRA -> RGBA
            }
            RgbaImage::from_raw(w as u32, h as u32, buf).ok_or_else(|| "图像缓冲尺寸不匹配".into())
        }
    }

    use std::time::Duration;
}

// ---------------------------------------------------------------------------
// 自身资源采样（GetProcessMemoryInfo + GetProcessTimes）
// ---------------------------------------------------------------------------
mod perf {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy)]
    pub struct Sample {
        pub working_set_bytes: u64,
        pub private_bytes: u64,
        pub cpu_seconds: f64,
    }

    fn ft_u64(f: &FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    /// 采样一次：工作集字节、私有字节（PrivateUsage）、内核+用户 CPU 时间（秒）。
    pub fn sample() -> Sample {
        unsafe {
            let h = GetCurrentProcess();
            let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let mut ws = 0u64;
            let mut priv_bytes = 0u64;
            match GetProcessMemoryInfo(
                h,
                &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS,
                pmc.cb,
            ) {
                Ok(()) => {
                    ws = pmc.WorkingSetSize as u64;
                    priv_bytes = pmc.PrivateUsage as u64;
                }
                Err(e) => println!("[perf] GetProcessMemoryInfo 失败: {:?}", e),
            }
            let (mut created, mut exited, mut kernel, mut user) =
                (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            let mut cpu = 0.0f64;
            if let Err(e) = GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) {
                println!("[perf] GetProcessTimes 失败: {:?}", e);
            } else {
                cpu = (ft_u64(&kernel) + ft_u64(&user)) as f64 / 1.0e7;
            }
            Sample { working_set_bytes: ws, private_bytes: priv_bytes, cpu_seconds: cpu }
        }
    }

    /// 在 dur 内静置（分片睡眠、可被 deadline 提前打断），返回 (CPU 时间增量, 末样本, 实际静置时长)。
    pub fn cpu_delta_over(dur: Duration, deadline: Instant) -> (f64, Sample, Duration) {
        let a = sample();
        let mut slept = Duration::ZERO;
        while slept < dur && Instant::now() < deadline {
            let chunk = (dur - slept).min(Duration::from_millis(500));
            std::thread::sleep(chunk);
            slept += chunk;
        }
        let b = sample();
        let delta = (b.cpu_seconds - a.cpu_seconds).max(0.0);
        (delta, b, slept)
    }
}

// ---------------------------------------------------------------------------
// DWM 背景（DwmSetWindowAttribute）
// ---------------------------------------------------------------------------
mod dwm {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_HOSTBACKDROPBRUSH,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    };

    // DWM_SYSTEMBACKDROP_TYPE 数值（winui 文档值）
    pub const DWMSBT_NONE: i32 = 1; // 无背景
    pub const DWMSBT_MAINWINDOW: i32 = 2; // Mica
    pub const DWMSBT_TRANSIENTWINDOW: i32 = 3; // Acrylic

    pub fn backdrop_name(v: i32) -> &'static str {
        match v {
            DWMSBT_NONE => "DWMSBT_NONE",
            DWMSBT_MAINWINDOW => "DWMSBT_MAINWINDOW(Mica)",
            DWMSBT_TRANSIENTWINDOW => "DWMSBT_TRANSIENTWINDOW(Acrylic)",
            _ => "?",
        }
    }

    fn set_attr_u32(hwnd: isize, attr: DWMWINDOWATTRIBUTE, val: u32) -> bool {
        if hwnd == 0 {
            return false;
        }
        unsafe {
            DwmSetWindowAttribute(HWND(hwnd as _), attr, &val as *const u32 as _, 4).is_ok()
        }
    }

    /// 清掉 DWMWA_USE_HOSTBACKDROPBRUSH（winit/Slint 均不设它，见 report；幂等清理）。
    pub fn clear_host_backdrop(hwnd: isize) -> bool {
        set_attr_u32(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, 0)
    }

    pub fn set_backdrop(hwnd: isize, backdrop: i32) -> bool {
        set_attr_u32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, backdrop as u32)
    }

    pub fn set_dark(hwnd: isize, dark: bool) -> bool {
        set_attr_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32)
    }
}

// ---------------------------------------------------------------------------
// 从 raw-window-handle 取 HWND
// ---------------------------------------------------------------------------
fn hwnd_of(win: &slint::Window) -> isize {
    use raw_window_handle::HasWindowHandle as _;
    win.window_handle()
        .window_handle()
        .ok()
        .and_then(|h| match h.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 门控 v3（复制自 G1 探针 wait_user_idle）：五项条件同时满足才放行
//   1) 键鼠连续空闲 >= 45 秒（GetLastInputInfo；idle 回退即有新输入）
//   2) 前台不是全屏窗口（GetWindowRect == 显示器矩形；排除桌面/Shell_TrayWnd/Progman）
//   3) 手柄 0..3 无新输入（XInputGetState dwPacketNumber 变化）
//   4) 前台进程不是提升（管理员）权限——elevated 前台时 UIPI 会丢弃本进程的全部注入
//   5) 总等待 <= 60 分钟，超时 BLOCKED
// 任一条件被打破即重置空闲计时。
// ---------------------------------------------------------------------------
fn wait_user_idle() -> bool {
    let deadline = Instant::now() + Duration::from_secs(3600);
    let mut clean_since = Instant::now();
    let mut prev_idle: u32 = u32::MAX;
    let mut xinput_base = [0u32; 4];
    let connected = win::xinput_baseline(&mut xinput_base);
    println!(
        "[gate] 门控 v3 启动：键鼠空闲>=45s + 前台非全屏 + 手柄无输入 + 前台非提升权限（已连接手柄 {} 个），上限 60 分钟",
        connected
    );
    loop {
        let mut reset_reason: Option<String> = None;
        let idle = win::user_idle_ms().unwrap_or(0);
        // 键鼠：仅当 idle 回退（发生了真实的新输入）才重置
        if idle < prev_idle {
            reset_reason = Some(format!("键鼠输入（最后输入距今 {} ms）", idle));
        }
        prev_idle = idle;
        if reset_reason.is_none() && win::foreground_is_fullscreen() {
            let cls = win::foreground_classname().unwrap_or_default();
            reset_reason = Some(format!("前台全屏窗口（类名 {}）", cls));
        }
        if reset_reason.is_none() && win::foreground_is_elevated() {
            let cls = win::foreground_classname().unwrap_or_default();
            reset_reason = Some(format!("前台进程为提升权限（类名 {}），UIPI 会丢弃注入", cls));
        }
        if reset_reason.is_none() {
            if let Some(idx) = win::xinput_changed(&mut xinput_base) {
                reset_reason = Some(format!("手柄 {} 有输入", idx));
            }
        }
        if let Some(reason) = reset_reason {
            clean_since = Instant::now();
            println!("[gate] 重置空闲计时: {}", reason);
        }
        if clean_since.elapsed() >= Duration::from_millis(45_000) && idle >= 45_000 {
            let cls = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
            let fs = win::foreground_is_fullscreen();
            let el = win::foreground_is_elevated();
            println!(
                "[gate] 五项条件连续满足 45 秒，通过门控（放行时前台类名={}，全屏={}，提升={})",
                cls, fs, el
            );
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

// ---------------------------------------------------------------------------
// driver 线程的辅助动作
// ---------------------------------------------------------------------------

/// 分片睡眠，可被 deadline 打断；返回 false 表示已到时间上限。
fn sleepy(dur: Duration, deadline: Instant) -> bool {
    let mut remain = dur;
    while remain > Duration::ZERO {
        if Instant::now() >= deadline {
            return false;
        }
        let chunk = remain.min(Duration::from_millis(200));
        std::thread::sleep(chunk);
        remain = remain.saturating_sub(chunk);
    }
    Instant::now() < deadline
}

fn wait_hwnd(deadline: Instant) -> Option<isize> {
    loop {
        let h = PANEL_HWND.load(Ordering::SeqCst);
        if h != 0 {
            return Some(h);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// show（Timer 执行，show 前记 SHOW_QPC）+ SetForegroundWindow 确认。
/// winit 窗口惰性创建：show 后由 Timer 抓 HWND，这里最多等 2 秒。
fn show_and_focus() {
    SHOW_FLAG.store(true, Ordering::SeqCst);
    let mut hwnd = PANEL_HWND.load(Ordering::SeqCst);
    for _ in 0..40 {
        if hwnd != 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        hwnd = PANEL_HWND.load(Ordering::SeqCst);
    }
    if hwnd != 0 {
        let _ = win::force_foreground(hwnd);
        let got = win::foreground_is(hwnd);
        tlog(&format!(
            "show 完成；SetForegroundWindow 后拿到前台 = {}",
            got
        ));
    } else {
        tlog("show 后 2 秒内未捕获 HWND，无法 SetForegroundWindow");
    }
}

fn hide_panel() {
    HIDE_FLAG.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(200));
}

fn dist_rgb(p: &[u8; 4], q: [u8; 4]) -> f64 {
    let d = |a: u8, b: u8| -> f64 { (a as f64 - b as f64).powi(2) };
    (d(p[0], q[0]) + d(p[1], q[1]) + d(p[2], q[2])).sqrt()
}

/// 读像素函数：返回截图中指定坐标的 RGBA 值（坐标越界返回 [0,0,0,0]）。
fn pixel_at(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    if x >= img.width() || y >= img.height() {
        return [0, 0, 0, 0];
    }
    let p = img.get_pixel(x, y);
    [p[0], p[1], p[2], p[3]]
}

/// 截取面板矩形外扩 4px，保存 PNG，读窗口四角外侧 2px 与参考点像素并自动判断圆角外透明。
/// 前台为全屏时跳过并记录。
fn capture_panel(tag: &str, deadline: Instant) -> bool {
    if win::foreground_is_fullscreen() {
        tlog(&format!("[截图] 前台为全屏窗口，跳过 {} 截图", tag));
        return false;
    }
    let hwnd = PANEL_HWND.load(Ordering::SeqCst);
    let Some((l, t, r, b)) = win::window_rect(hwnd) else {
        tlog(&format!("[截图] 取窗口矩形失败，跳过 {}", tag));
        return false;
    };
    let (sw, sh) = win::screen_size();
    const PAD: i32 = 4; // 外扩 4 像素（只为看清圆角边缘）
    let x0 = (l - PAD).max(0);
    let y0 = (t - PAD).max(0);
    let x1 = (r + PAD).min(sw);
    let y1 = (b + PAD).min(sh);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        tlog(&format!("[截图] 非法截图区域 {}x{}，跳过 {}", w, h, tag));
        return false;
    }
    let img = match win::capture_rect(x0, y0, w, h) {
        Ok(img) => img,
        Err(e) => {
            tlog(&format!("[截图] {} 截屏失败: {}", tag, e));
            return false;
        }
    };
    let (iw, ih) = (img.width(), img.height());

    // 窗口矩形四角"外侧"2px（截图内偏移 = 外扩 4 - 2 = 2）与标题条中心参考色
    let c = (PAD as u32 - 2).min(iw.min(ih) / 2);
    let corners: [(u32, u32); 4] = [
        (c, c),
        (iw - 1 - c, c),
        (c, ih - 1 - c),
        (iw - 1 - c, ih - 1 - c),
    ];
    let refp = pixel_at(&img, iw / 2, (PAD as u32 + 16).min(ih - 1)); // 标题条中心（面板色参考）
    let mut diffs = [0.0f64; 4];
    let mut corner_colors = [[0u8; 4]; 4];
    for (i, c) in corners.iter().enumerate() {
        corner_colors[i] = pixel_at(&img, c.0, c.1);
        diffs[i] = dist_rgb(&corner_colors[i], refp);
    }
    let transparent_like = diffs.iter().all(|d| *d > 60.0);
    tlog(&format!(
        "[截图] {} 已保存（{}x{}，区域 {},{}-{},{}）；四角色={} 参考(标题条)={}",
        tag,
        iw,
        ih,
        x0,
        y0,
        x1,
        y1,
        corner_colors
            .iter()
            .map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
            .collect::<Vec<_>>()
            .join(","),
        format!("#{:02x}{:02x}{:02x}", refp[0], refp[1], refp[2])
    ));
    tlog(&format!(
        "[截图] {} 圆角外判断：四角与面板色距离 {:?} → {}",
        tag,
        diffs.iter().map(|d| format!("{:.0}", d)).collect::<Vec<_>>(),
        if transparent_like {
            "差异明显，圆角外透出背景（窗口透明生效）"
        } else {
            "差异不明显，圆角外未透出背景（不透明/需人工看图）"
        }
    ));
    let _ = deadline;
    img.save(format!("{}.png", tag))
        .map(|_| true)
        .unwrap_or_else(|e| {
            tlog(&format!("[截图] {} 保存 PNG 失败: {}", tag, e));
            false
        })
}

// ---------------------------------------------------------------------------
// 运行时间轴（driver 线程执行）
// ---------------------------------------------------------------------------
fn run_timeline(deadline: Instant, start_cursor: (i32, i32)) {
    let software = SOFTWARE_MODE.load(Ordering::SeqCst);

    // —— 步骤 1：隐藏态连续三个 30 秒窗口分别采样 CPU 增量（0-30 / 30-60 / 60-90 秒），
    // 用于判定第一轮 1.016 秒是一次性初始化还是持续占用；隐藏态内存取第 90 秒时点。
    tlog("[步骤1] 面板隐藏态，连续三个 30 秒窗口统计 CPU 时间增量…");
    let mut hidden_cpu = [0.0f64; 3];
    let mut hidden = perf::sample();
    for (i, w) in hidden_cpu.iter_mut().enumerate() {
        let (d, s, slept) = perf::cpu_delta_over(Duration::from_secs(30), deadline);
        *w = d;
        hidden = s;
        tlog(&format!(
            "[步骤1] 第 {} 个窗口（{}-{} 秒，实际 {:.1}s）CPU 时间增量 {:.3} 秒",
            i + 1,
            i * 30,
            (i + 1) * 30,
            slept.as_secs_f64(),
            d
        ));
    }
    tlog(&format!(
        "[步骤1] 隐藏态内存（第 90 秒时点）：工作集 {} KB，私有 {} KB",
        hidden.working_set_bytes / 1024,
        hidden.private_bytes / 1024
    ));
    let (h_ws, h_priv) = (hidden.working_set_bytes, hidden.private_bytes);
    save_results(|r| {
        r.hidden_ws = h_ws;
        r.hidden_priv = h_priv;
        r.hidden_cpu = hidden_cpu;
    });

    // —— 步骤 2：show（初始 DWM 背景由主线程在窗口创建时设置）+ 前台确认 + 等 DWM 稳定 + 截图。
    // winit 窗口惰性创建：先 show，再等 Timer 抓到 HWND（初始背景已在主线程设好）。
    tlog(&format!(
        "[步骤2] show 面板（初始 DWM 背景 = {}），SetForegroundWindow 确认前台",
        dwm::backdrop_name(if software { dwm::DWMSBT_NONE } else { dwm::DWMSBT_MAINWINDOW })
    ));
    show_and_focus();
    let Some(hwnd) = wait_hwnd(deadline) else {
        tlog("FATAL 未取到面板 HWND，无法继续");
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    };
    tlog(&format!("面板 HWND = {:#x}，已拿到", hwnd as usize));

    if !sleepy(Duration::from_millis(1500), deadline) {
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    }
    // 初始背景截图：femtovg = Mica（r3-mica）；软件模式 = NONE（r3-sw）
    if software {
        capture_panel("r3-sw", deadline);
        // 软件模式追加：切到 DWMSBT_MAINWINDOW，判断软件渲染下 Mica 是否生效
        let ok = dwm::set_backdrop(hwnd, dwm::DWMSBT_MAINWINDOW);
        tlog(&format!("[软件模式] {} 设置 = {}", dwm::backdrop_name(dwm::DWMSBT_MAINWINDOW), ok));
        if !sleepy(Duration::from_millis(1500), deadline) {
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        capture_panel("r3-sw-mica", deadline);
    } else {
        capture_panel("r3-mica", deadline);
    }

    // —— 步骤 3：显示态静置 CPU（面板显示、不滚动，静置 10 秒）+ 显示态内存
    tlog("[步骤3] 显示态静置 10 秒统计 CPU 时间增量（不滚动）…");
    let (shown_cpu, shown, slept3) = perf::cpu_delta_over(Duration::from_secs(10), deadline);
    tlog(&format!(
        "[步骤3] 显示态静置 {:.1} 秒 CPU 增量 {:.3} 秒；显示态内存：工作集 {} KB，私有 {} KB",
        slept3.as_secs_f64(),
        shown_cpu,
        shown.working_set_bytes / 1024,
        shown.private_bytes / 1024
    ));
    let (s_ws, s_priv) = (shown.working_set_bytes, shown.private_bytes);
    save_results(|r| {
        r.shown_ws = s_ws;
        r.shown_priv = s_priv;
        r.shown_idle_cpu_s = shown_cpu;
    });

    // —— 滚动性能测试：3 次，每次 2 秒（16ms × 6px 推进，0 → 约 750px），
    // 统计 RedrawRequested 次数、平均帧间隔、CPU 增量；取中位数进汇总。
    let mut scroll: Vec<(u32, f64, f64)> = Vec::new();
    for round in 1..=3u32 {
        REDRAW_COUNT.store(0, Ordering::SeqCst);
        let cpu_a = perf::sample();
        SCROLL_CMD.store(1, Ordering::SeqCst); // 主线程 Timer：清零 scroll-y 并启动 16ms 推进
        tlog(&format!("[滚动] 第 {} 次开始（2 秒，16ms/6px）", round));
        if !sleepy(Duration::from_millis(2400), deadline) {
            SCROLL_CMD.store(2, Ordering::SeqCst);
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        SCROLL_CMD.store(2, Ordering::SeqCst); // 停止并销毁推进 Timer
        sleepy(Duration::from_millis(150), deadline);
        let cpu_b = perf::sample();
        let frames = REDRAW_COUNT.load(Ordering::SeqCst);
        let interval = if frames > 0 { 2000.0 / frames as f64 } else { 0.0 };
        let cpu = (cpu_b.cpu_seconds - cpu_a.cpu_seconds).max(0.0);
        tlog(&format!(
            "[滚动] 第 {} 次：帧数 {}（2 秒内 RedrawRequested），平均帧间隔 {:.2} ms，CPU 增量 {:.3} 秒",
            round, frames, interval, cpu
        ));
        scroll.push((frames, interval, cpu));
        sleepy(Duration::from_millis(300), deadline);
    }
    save_results(|r| r.scroll = scroll.clone());
    let mut sf = scroll.iter().map(|s| s.0).collect::<Vec<_>>();
    sf.sort_unstable();
    let mut si = scroll.iter().map(|s| s.1).collect::<Vec<_>>();
    si.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut sc = scroll.iter().map(|s| s.2).collect::<Vec<_>>();
    sc.sort_by(|a, b| a.partial_cmp(b).unwrap());
    tlog(&format!(
        "[滚动] 3 次中位数：帧数 {}，平均帧间隔 {:.2} ms，CPU 增量 {:.3} 秒",
        sf.get(1).copied().unwrap_or(0),
        si.get(1).copied().unwrap_or(0.0),
        sc.get(1).copied().unwrap_or(0.0)
    ));

    if !software {
        // —— 步骤 4：Acrylic → NONE
        let ok = dwm::set_backdrop(hwnd, dwm::DWMSBT_TRANSIENTWINDOW);
        tlog(&format!("[步骤4a] {} 设置 = {}", dwm::backdrop_name(dwm::DWMSBT_TRANSIENTWINDOW), ok));
        if !sleepy(Duration::from_millis(1500), deadline) {
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        capture_panel("r3-acrylic", deadline);

        let ok = dwm::set_backdrop(hwnd, dwm::DWMSBT_NONE);
        tlog(&format!("[步骤4b] {} 设置 = {}", dwm::backdrop_name(dwm::DWMSBT_NONE), ok));
        if !sleepy(Duration::from_millis(1500), deadline) {
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        capture_panel("r3-none", deadline);

        // —— 步骤 5：暗模式 + Mica
        let okd = dwm::set_dark(hwnd, true);
        let ok = dwm::set_backdrop(hwnd, dwm::DWMSBT_MAINWINDOW);
        tlog(&format!(
            "[步骤5] IMMERSIVE_DARK_MODE=1 → {}；{} 设置 = {}",
            okd,
            dwm::backdrop_name(dwm::DWMSBT_MAINWINDOW),
            ok
        ));
        if !sleepy(Duration::from_millis(1500), deadline) {
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        capture_panel("r3-mica-dark", deadline);
    }

    // —— 步骤 6：唤出延迟 5 次
    let mut delays: Vec<u64> = Vec::new();
    for i in 1..=5u32 {
        hide_panel();
        if !sleepy(Duration::from_millis(1000), deadline) {
            break;
        }
        SHOW_FLAG.store(true, Ordering::SeqCst); // Timer：记 SHOW_QPC → show() → RedrawRequested 记 REDRAW_QPC
        if !sleepy(Duration::from_millis(500), deadline) {
            break;
        }
        let sq = SHOW_QPC.load(Ordering::SeqCst);
        let rq = REDRAW_QPC.load(Ordering::SeqCst);
        if rq != 0 && rq >= sq {
            let us = qpc_delta_us(sq, rq);
            delays.push(us);
            tlog(&format!(
                "[步骤6] 第 {} 次唤出延迟 = {} us（{} ms）",
                i,
                us,
                us / 1000
            ));
        } else {
            tlog(&format!("[步骤6] 第 {} 次未捕获 RedrawRequested（show_qpc={} redraw_qpc={}）", i, sq, rq));
        }
    }
    let mut sorted = delays.clone();
    sorted.sort_unstable();
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0);
    let maxv = sorted.last().copied().unwrap_or(0);
    tlog(&format!(
        "[步骤6] 5 次延迟（us）= {:?}，中位数 {} us（{} ms），最大 {} us（{} ms）",
        delays,
        median,
        median / 1000,
        maxv,
        maxv / 1000
    ));
    save_results(|r| r.delays_us = delays.clone());

    // —— 步骤 7：拖动与缩放复验（重新 show + 前台确认 + 提升检查 + 20 步渐进注入 +
    // 失败时 WM_NCLBUTTONDOWN 对照实验）
    if !sleepy(Duration::from_millis(300), deadline) {
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    }
    drag_resize_retest(hwnd, deadline);

    // —— 步骤 8：再次隐藏态（hide + 30 秒静置 CPU 增量 + 内存），鼠标移回起点
    hide_panel();
    win::set_cursor(start_cursor.0, start_cursor.1);
    tlog("[步骤8] 面板已隐藏，鼠标移回起点，静置 30 秒统计 CPU 时间增量…");
    let (h2_cpu, hidden2, slept2) = perf::cpu_delta_over(Duration::from_secs(30), deadline);
    tlog(&format!(
        "[步骤8] 实际静置 {:.1} 秒，CPU 时间增量 {:.3} 秒；再次隐藏态内存：工作集 {} KB，私有 {} KB",
        slept2.as_secs_f64(),
        h2_cpu,
        hidden2.working_set_bytes / 1024,
        hidden2.private_bytes / 1024
    ));
    let (h2_ws, h2_priv) = (hidden2.working_set_bytes, hidden2.private_bytes);
    save_results(|r| {
        r.hidden2_ws = h2_ws;
        r.hidden2_priv = h2_priv;
        r.hidden2_cpu_s = h2_cpu;
    });

    // —— 步骤 9：退出
    tlog("[步骤9] 请求退出事件循环");
    QUIT_FLAG.store(true, Ordering::SeqCst);
}

/// 步骤 7 复验：按排查顺序执行拖动与缩放。
fn drag_resize_retest(hwnd: isize, deadline: Instant) {
    // 1. 重新 show 面板并 SetForegroundWindow，确认拿到前台
    show_and_focus();
    let fg_is_panel = win::foreground_is(hwnd);
    tlog(&format!(
        "[复验-1] 重新 show + SetForegroundWindow 后 GetForegroundWindow == 面板 HWND = {}",
        fg_is_panel
    ));

    // 2. 注入前记录前台窗口的类名与提升状态
    let mut cls = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
    let mut el = win::foreground_is_elevated();
    tlog(&format!("[复验-2] 注入前前台：类名=\"{}\"，提升={}", cls, el));

    // 3. 前台是提升进程：等 5 秒再查一次，仍是则放弃并写明原因
    if el {
        tlog("[复验-3] 前台为提升进程，等 5 秒后复查…");
        if !sleepy(Duration::from_secs(5), deadline) {
            return;
        }
        cls = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
        el = win::foreground_is_elevated();
        if el {
            tlog(&format!(
                "[复验-3] 前台仍为提升进程（类名=\"{}\"）——UIPI 会静默丢弃全部注入，放弃拖动与缩放复验",
                cls
            ));
            return;
        }
        tlog(&format!("[复验-3] 复查通过：前台已切换为非提升进程（类名=\"{}\"）", cls));
    }

    // 4. SendInput 拖动（20 步渐进，每步 15ms，按下后 100ms / 松开前 100ms）
    let drag_ok = drag_or_resize_once(hwnd, false, deadline);
    // 6. 缩放同理（右下角 HTBOTTOMRIGHT）
    let resize_ok = drag_or_resize_once(hwnd, true, deadline);
    if drag_ok && resize_ok {
        tlog("[复验] 结论：SendInput 拖动与缩放均生效（第二轮失效疑似注入时前台环境问题）");
    }
}

/// 单次拖动/缩放测试：先 SendInput（20 步渐进），位移为 0 时做 WM_NCLBUTTONDOWN 对照实验。
/// resize=false 拖动（HTCAPTION，标题栏中点，+100px），true 缩放（HTBOTTOMRIGHT，右下角，+50px）。
fn drag_or_resize_once(hwnd: isize, resize: bool, deadline: Instant) -> bool {
    let Some((l, t, r, b)) = win::window_rect(hwnd) else {
        tlog("[复验] 取窗口矩形失败，跳过本次测试");
        return false;
    };
    let snap_req_before = if resize { 3 } else { 1 };
    let snap_req_after = if resize { 4 } else { 2 };
    let (grab, target, what) = if resize {
        ((r - 3, b - 3), (r + 47, b + 47), "缩放（右下角 +50px，HTBOTTOMRIGHT）")
    } else {
        (((l + r) / 2, t + 16), ((l + r) / 2 + 100, t + 16), "拖动（标题栏中点 +100px，HTCAPTION）")
    };

    SNAP_REQUEST.store(snap_req_before, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    let (a0, b0) = (SNAP_A.load(Ordering::SeqCst), SNAP_B.load(Ordering::SeqCst));

    // 注入前的环境快照（供排查）
    let cls = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
    let el = win::foreground_is_elevated();
    let fg = win::foreground_is(hwnd);
    tlog(&format!(
        "[复验-4{}] SendInput {}：按下点 {:?}，注入前前台=\"{}\" 提升={} 面板持前台={}",
        if resize { "b" } else { "a" },
        what,
        grab,
        cls,
        el,
        fg
    ));
    win::drag_to(grab, target, 20);
    std::thread::sleep(Duration::from_millis(300));
    SNAP_REQUEST.store(snap_req_after, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    let (a1, b1) = (SNAP_A.load(Ordering::SeqCst), SNAP_B.load(Ordering::SeqCst));
    let moved = (a1 - a0, b1 - b0);
    tlog(&format!(
        "[复验-4{}] SendInput 结果：{} 前=({},{}) 后=({},{}) 变化=({},{})",
        if resize { "b" } else { "a" },
        if resize { "size" } else { "position" },
        a0, b0, a1, b1, moved.0, moved.1
    ));
    if moved.0 != 0 || moved.1 != 0 {
        return true;
    }

    // 5. 对照实验：直接 PostMessage WM_NCLBUTTONDOWN（绕过 Slint/winit drag_window 路径），
    // 再用 SendInput 移动鼠标，看窗口是否跟随。
    tlog(&format!(
        "[复验-5{}] SendInput 无效，做 WM_NCLBUTTONDOWN 对照实验（ht={}，坐标 {:?}）",
        if resize { "b" } else { "a" },
        if resize { "HTBOTTOMRIGHT" } else { "HTCAPTION" },
        grab
    ));
    // 窗口可能被移动过，重新取矩形
    let Some((l2, t2, r2, b2)) = win::window_rect(hwnd) else {
        return false;
    };
    let (grab2, target2) = if resize {
        ((r2 - 3, b2 - 3), (r2 + 47, b2 + 47))
    } else {
        (((l2 + r2) / 2, t2 + 16), ((l2 + r2) / 2 + 100, t2 + 16))
    };
    SNAP_REQUEST.store(snap_req_before, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    let (a2, b2v) = (SNAP_A.load(Ordering::SeqCst), SNAP_B.load(Ordering::SeqCst));
    let posted = win::post_nc_lbutton_down(hwnd, if resize { 17 } else { 2 }, grab2.0, grab2.1);
    tlog(&format!(
        "[复验-5{}] PostMessageW(WM_NCLBUTTONDOWN) = {}，随后 SendInput 渐进移动并松开",
        if resize { "b" } else { "a" },
        posted
    ));
    win::send_move_and_release(grab2, target2, 20);
    std::thread::sleep(Duration::from_millis(400));
    SNAP_REQUEST.store(snap_req_after, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    let (a3, b3) = (SNAP_A.load(Ordering::SeqCst), SNAP_B.load(Ordering::SeqCst));
    let moved2 = (a3 - a2, b3 - b2v);
    tlog(&format!(
        "[复验-5{}] 对照实验结果：{} 前=({},{}) 后=({},{}) 变化=({},{}) → winit 系统拖动路径 {}注入输入",
        if resize { "b" } else { "a" },
        if resize { "size" } else { "position" },
        a2, b2v, a3, b3, moved2.0, moved2.1,
        if moved2.0 != 0 || moved2.1 != 0 { "响应" } else { "不响应" }
    ));
    let _ = deadline;
    moved2.0 != 0 || moved2.1 != 0
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------
fn real_main() -> i32 {
    let software = std::env::args().any(|a| a == "--software");
    if software {
        // 必须在 Slint 初始化之前设置；软件模式下跳过 BackendSelector，让环境变量生效
        std::env::set_var("SLINT_BACKEND", "winit-software");
        SOFTWARE_MODE.store(true, Ordering::SeqCst);
    }

    println!("=== IconDock G2 观感与资源占用探针（pid={}，模式={}）===", std::process::id(), if software { "software" } else { "femtovg" });

    // 1. 门控（不创建任何窗口/托盘）
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());
    let _ = qpc_freq();

    // 记录鼠标起点与放行时的前台窗口信息（类名/是否全屏/是否提升）
    let start_cursor = win::cursor_pos();
    let fg_class = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
    let fg_fs = win::foreground_is_fullscreen();
    let fg_el = win::foreground_is_elevated();
    let (sw, sh) = win::screen_size();
    tlog(&format!(
        "放行时前台：类名=\"{}\"，全屏={}，提升={}；鼠标起点 ({},{})；屏幕 {}x{}",
        fg_class, fg_fs, fg_el, start_cursor.0, start_cursor.1, sw, sh
    ));

    // 2. Slint 初始化（GPU 模式固定 winit+femtovg；软件模式靠 SLINT_BACKEND）
    if !software {
        if let Err(e) = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("femtovg".into())
            .select()
        {
            tlog(&format!("FATAL BackendSelector 失败: {:?}", e));
            return 2;
        }
    }

    let panel = ProbePanel::new().expect("ProbePanel::new");
    let _ = panel.hide(); // 面板先隐藏
    tlog("面板已创建并 hide()");

    // 居中 720x520（缩放 100%，逻辑=物理）
    panel.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(
        (sw - 720) / 2,
        (sh - 520) / 2,
    )));

    // 3. 网格数据：200 条目 → 25 行 x 8 列，行分组的嵌套 VecModel；颜色固定种子（HSL 黄金角）
    let mut rows: Vec<IconRow> = Vec::with_capacity(25);
    for r in 0..25u32 {
        let mut cells: Vec<IconEntry> = Vec::with_capacity(8);
        for c in 0..8u32 {
            let i = r * 8 + c;
            cells.push(IconEntry {
                name: format!("item-{:03}", i).into(),
                color: entry_color(i),
            });
        }
        rows.push(IconRow { cells: ModelRc::new(Rc::new(VecModel::from(cells))) });
    }
    panel.set_rows(ModelRc::new(Rc::new(VecModel::from(rows))));
    tlog("网格数据已注入：25 行 x 8 列 = 200 条目");

    // 4. 托盘（保证 hide 后事件循环继续运行）
    let tray = DockTray::new().expect("DockTray::new");
    tray.on_tray_clicked(|| {
        tlog("托盘 clicked（菜单激活）");
    });
    tlog("托盘组件已创建");

    // 5. winit 事件：首个 RedrawRequested 记 QPC（唤出延迟终点）；全部 RedrawRequested 计数（滚动性能）
    panel.window().on_winit_window_event(|_win, event| {
        if matches!(
            event,
            slint::winit_030::winit::event::WindowEvent::RedrawRequested
        ) {
            REDRAW_COUNT.fetch_add(1, Ordering::SeqCst);
            if !REDRAW_CAPTURED.swap(true, Ordering::SeqCst) {
                REDRAW_QPC.store(qpc_now(), Ordering::SeqCst);
            }
        }
        EventResult::Propagate
    });

    // 6. 主线程 Timer：补抓 HWND、消费 SHOW/HIDE/快照/退出 flag
    let timer = slint::Timer::default();
    let panel_t = panel.as_weak();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
        if PANEL_HWND.load(Ordering::SeqCst) == 0 {
            if let Some(p) = panel_t.upgrade() {
                let h = hwnd_of(p.window());
                if h != 0 {
                    PANEL_HWND.store(h, Ordering::SeqCst);
                    tlog(&format!("面板 HWND 已捕获 = {:#x}", h as usize));
                    // 窗口实体创建后立刻（主线程）设置初始 DWM 背景：
                    // femtovg 模式 = Mica，软件模式 = NONE（winit/Slint 均不设 DWM 属性，
                    // 首次设置前按计划清一次 HOSTBACKDROPBRUSH，幂等）
                    dwm::clear_host_backdrop(h);
                    let init = if SOFTWARE_MODE.load(Ordering::SeqCst) {
                        dwm::DWMSBT_NONE
                    } else {
                        dwm::DWMSBT_MAINWINDOW
                    };
                    let ok = dwm::set_backdrop(h, init);
                    tlog(&format!(
                        "初始 DWM 背景 {} 设置 = {}",
                        dwm::backdrop_name(init),
                        ok
                    ));
                }
            }
        }
        if SHOW_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(p) = panel_t.upgrade() {
                SHOW_QPC.store(qpc_now(), Ordering::SeqCst);
                REDRAW_QPC.store(0, Ordering::SeqCst);
                REDRAW_CAPTURED.store(false, Ordering::SeqCst);
                let _ = p.show();
            }
        }
        if HIDE_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(p) = panel_t.upgrade() {
                let _ = p.hide();
            }
        }
        let snap = SNAP_REQUEST.swap(0, Ordering::SeqCst);
        if snap != 0 {
            if let Some(p) = panel_t.upgrade() {
                let w = p.window();
                let pos = w.position(); // PhysicalPosition（i32）
                let size = w.size(); // PhysicalSize（u32）
                match snap {
                    1 | 2 => {
                        SNAP_A.store(pos.x, Ordering::SeqCst);
                        SNAP_B.store(pos.y, Ordering::SeqCst);
                    }
                    _ => {
                        SNAP_A.store(size.width as i32, Ordering::SeqCst);
                        SNAP_B.store(size.height as i32, Ordering::SeqCst);
                    }
                }
            }
        }
        // 滚动测试命令：1=启动 16ms 推进 Timer（先清零滚动位置），2=停止并销毁 Timer
        match SCROLL_CMD.swap(0, Ordering::SeqCst) {
            1 => {
                if let Some(p) = panel_t.upgrade() {
                    p.set_scroll_y(0.0);
                }
                SCROLL_STEPS.store(0, Ordering::SeqCst);
                SCROLL_ACTIVE.store(true, Ordering::SeqCst);
                let weak = panel_t.clone();
                SCROLL_TIMER.with(|slot| {
                    let mut s = slot.borrow_mut();
                    let t = slint::Timer::default();
                    t.start(
                        slint::TimerMode::Repeated,
                        Duration::from_millis(16),
                        move || {
                            if !SCROLL_ACTIVE.load(Ordering::SeqCst) {
                                return;
                            }
                            let n = SCROLL_STEPS.fetch_add(1, Ordering::SeqCst) + 1;
                            if let Some(p) = weak.upgrade() {
                                // 每 16ms 推进 6px；125 步 ≈ 2 秒 ≈ 750px，此后置空转等待停止命令
                                if n <= 125 {
                                    p.set_scroll_y(n as f32 * 6.0);
                                }
                            }
                            if n > 125 {
                                SCROLL_ACTIVE.store(false, Ordering::SeqCst);
                            }
                        },
                    );
                    *s = Some(t);
                });
                tlog("滚动 Timer 已启动（16ms / 6px）");
            }
            2 => {
                SCROLL_ACTIVE.store(false, Ordering::SeqCst);
                SCROLL_TIMER.with(|slot| {
                    *slot.borrow_mut() = None; // drop 即 stop
                });
            }
            _ => {}
        }
        if QUIT_FLAG.swap(false, Ordering::SeqCst) {
            tlog("Timer：quit_event_loop");
            slint::quit_event_loop().ok();
        }
    });

    // 7. driver 线程：按时间轴执行全部测量
    // 第三轮步骤增多（隐藏态 90 秒三窗口 + 显示态静置 10 秒 + 滚动 6 秒 + 再隐藏 30 秒），
    // 上限由 120 秒放宽到 300 秒。
    let driver = {
        let deadline = Instant::now() + Duration::from_secs(300);
        std::thread::spawn(move || {
            tlog(&format!(
                "driver 启动：运行阶段上限 300 秒（deadline = {:?}），模式={}",
                deadline,
                if SOFTWARE_MODE.load(Ordering::SeqCst) { "software" } else { "femtovg" }
            ));
            run_timeline(deadline, start_cursor);
        })
    };

    // 8. 事件循环（常驻，直到 driver 置 QUIT_FLAG）
    let loop_result = slint::run_event_loop();
    let _ = loop_result;

    // 9. 汇总打印
    let _ = driver.join();
    tlog("事件循环已退出，打印汇总");
    if let Ok(slot) = RESULTS.lock() {
        if let Some(r) = slot.as_ref() {
            let kb = |v: u64| -> String {
                if v == 0 { "未测量".into() } else { format!("{} KB", v / 1024) }
            };
            println!("=== 汇总（模式={}）===", if software { "software" } else { "femtovg" });
            println!(
                "内存-隐藏态:   工作集 {}，私有 {}",
                kb(r.hidden_ws),
                kb(r.hidden_priv)
            );
            println!(
                "内存-显示态:   工作集 {}，私有 {}",
                kb(r.shown_ws),
                kb(r.shown_priv)
            );
            println!(
                "内存-再次隐藏态: 工作集 {}，私有 {}",
                kb(r.hidden2_ws),
                kb(r.hidden2_priv)
            );
            if !r.delays_us.is_empty() {
                let mut v = r.delays_us.clone();
                v.sort_unstable();
                let med = v[v.len() / 2];
                println!(
                    "唤出延迟（us）: {:?}；中位数 {} us（{} ms）；最大 {} us（{} ms）",
                    r.delays_us,
                    med,
                    med / 1000,
                    v[v.len() - 1],
                    v[v.len() - 1] / 1000
                );
            }
            println!(
                "CPU-隐藏态三个 30 秒窗口: {:.3} / {:.3} / {:.3} 秒（判定一次性 vs 持续）",
                r.hidden_cpu[0], r.hidden_cpu[1], r.hidden_cpu[2]
            );
            println!("CPU-再次隐藏态 30 秒静置增量: {:.3} 秒", r.hidden2_cpu_s);
            println!("CPU-显示态静置 10 秒增量: {:.3} 秒", r.shown_idle_cpu_s);
            if !r.scroll.is_empty() {
                let mut sf = r.scroll.iter().map(|s| s.0).collect::<Vec<_>>();
                sf.sort_unstable();
                let mut si = r.scroll.iter().map(|s| s.1).collect::<Vec<_>>();
                si.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let mut sc = r.scroll.iter().map(|s| s.2).collect::<Vec<_>>();
                sc.sort_by(|a, b| a.partial_cmp(b).unwrap());
                println!(
                    "滚动（中位数）: 帧数 {} / 2 秒，平均帧间隔 {:.2} ms，CPU 增量 {:.3} 秒；各次={:?}",
                    sf[sf.len() / 2],
                    si[si.len() / 2],
                    sc[sc.len() / 2],
                    r.scroll
                );
            }
        } else {
            tlog("汇总缺失（driver 未写入结果）");
        }
    }
    tlog("EXIT");
    0
}

fn main() {
    std::process::exit(real_main());
}

// ---------------------------------------------------------------------------
// 固定种子颜色：HSL 黄金角步进（137.508°），无随机数，可复现——用于像素判断
// ---------------------------------------------------------------------------
fn hsl_to_rgb(h_deg: f64, s: f64, l: f64) -> slint::Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h_deg / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let f = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    slint::Color::from_rgb_u8(f(r1), f(g1), f(b1))
}

fn entry_color(i: u32) -> slint::Color {
    let hue = (i as f64 * 137.508) % 360.0;
    hsl_to_rgb(hue, 0.62, 0.56)
}
