// A1 探针 B：200 个真实 PNG 图标在 Slint 软件渲染下的成本。
// 在 g2 探针（纯色方块）基础上改造：条目从颜色方块换成 10 张 256px PNG（w3 素材）循环使用，
// 每个条目独立 Image::load_from_path 加载（贴近 icon-cache 每条目一个 PNG 的真实形态），
// 显示尺寸 64x64。固定软件渲染（SLINT_BACKEND=winit-software）。
// 门控（五条件，复制自 g2/g1 探针）通过后时间轴（上限 60 秒）：
//   1) show + 稳定 3 秒 → 显示态内存样本（工作集/私有）
//   2) 滚动 3 轮 x 2 秒（16ms/6px）→ RedrawRequested 帧数与 CPU 增量，取中位数
//   3) 唤出延迟 5 次（hide→show→首个 RedrawRequested QPC），取中位数
//   4) 最终 hide + 3 秒 → 隐藏态内存样本（对照第 1 节"隐藏态私有 20 MB"目标）
//   5) 退出
// 门控失败打印 "BLOCKED: user active"，退出码 3，不显示任何窗口。

use slint::{ModelRc, VecModel};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

slint::include_modules!();

const ICON_DIR: &str = "C:/Users/<user>/AppData/Local/Temp/icondock-spike/w3-win32-data/icons";
const ICON_FILES: [&str; 10] = [
    "lnk_00.png", "lnk_01.png", "lnk_02.png", "lnk_03.png", "lnk_04.png",
    "store_00.png", "store_01.png", "store_02.png", "store_03.png", "store_04.png",
];

// ---------------------------------------------------------------------------
// 共享状态（driver 线程与主线程之间只走原子 + flag）
// ---------------------------------------------------------------------------
static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static SHOW_FLAG: AtomicBool = AtomicBool::new(false);
static HIDE_FLAG: AtomicBool = AtomicBool::new(false);
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
static SHOW_QPC: AtomicU64 = AtomicU64::new(0);
static REDRAW_QPC: AtomicU64 = AtomicU64::new(0);
static REDRAW_CAPTURED: AtomicBool = AtomicBool::new(false);
static REDRAW_COUNT: AtomicU32 = AtomicU32::new(0);
static SCROLL_CMD: AtomicU32 = AtomicU32::new(0);
static SCROLL_ACTIVE: AtomicBool = AtomicBool::new(false);
static SCROLL_STEPS: AtomicU32 = AtomicU32::new(0);

static T0: OnceLock<Instant> = OnceLock::new();
static QPC_FREQ: OnceLock<u64> = OnceLock::new();
thread_local! {
    static SCROLL_TIMER: std::cell::RefCell<Option<slint::Timer>> = const { std::cell::RefCell::new(None) };
}

#[derive(Default)]
struct Results {
    shown_ws: u64,
    shown_priv: u64,
    hidden_ws: u64,
    hidden_priv: u64,
    delays_us: Vec<u64>,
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
// Win32 封装（只保留门控与前台需要的部分）
// ---------------------------------------------------------------------------
mod win {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
        GetWindowRect, GetWindowThreadProcessId, SetForegroundWindow,
    };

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

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn foreground_hwnd() -> isize {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() { 0 } else { h.0 as isize }
        }
    }

    pub fn foreground_classname() -> Option<String> {
        let h = foreground_hwnd();
        if h == 0 {
            return None;
        }
        unsafe {
            let mut buf = [0u16; 96];
            let n = GetClassNameW(HWND(h as _), &mut buf);
            Some(String::from_utf16_lossy(&buf[..n.max(0) as usize]))
        }
    }

    pub fn xinput_baseline(base: &mut [u32; 4]) -> usize {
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

    pub fn xinput_changed(base: &mut [u32; 4]) -> Option<usize> {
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
}

// ---------------------------------------------------------------------------
// 自身资源采样（GetProcessMemoryInfo + GetProcessTimes）
// ---------------------------------------------------------------------------
mod perf {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    #[derive(Clone, Copy)]
    pub struct Sample {
        pub working_set_bytes: u64,
        pub private_bytes: u64,
        pub cpu_seconds: f64,
    }

    fn ft_u64(f: &FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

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
}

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
// 门控 v3（逐字复制自 g2/g1 探针 wait_user_idle）
// ---------------------------------------------------------------------------
fn wait_user_idle() -> bool {
    // 门控 v4：本探针不注入输入，按任务要求去掉"前台非提升权限"检查。
    // 保留四条：键鼠连续空闲>=45s + 前台非全屏 + 手柄无输入；上限 20 分钟。
    let deadline = Instant::now() + Duration::from_secs(1200);
    let mut clean_since = Instant::now();
    let mut prev_idle: u32 = u32::MAX;
    let mut xinput_base = [0u32; 4];
    let connected = win::xinput_baseline(&mut xinput_base);
    println!(
        "[gate] 门控 v4 启动：键鼠空闲>=45s + 前台非全屏 + 手柄无输入（已连接手柄 {} 个），上限 20 分钟",
        connected
    );
    loop {
        let mut reset_reason: Option<String> = None;
        let idle = win::user_idle_ms().unwrap_or(0);
        if idle < prev_idle {
            reset_reason = Some(format!("键鼠输入（最后输入距今 {} ms）", idle));
        }
        prev_idle = idle;
        if reset_reason.is_none() && win::foreground_is_fullscreen() {
            let cls = win::foreground_classname().unwrap_or_default();
            reset_reason = Some(format!("前台全屏窗口（类名 {}）", cls));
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
            println!(
                "[gate] 四项条件连续满足 45 秒，通过门控（放行时前台类名={}，全屏={})",
                cls, fs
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
// driver 辅助
// ---------------------------------------------------------------------------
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
        let _ = win::set_foreground(hwnd);
        tlog(&format!("show 完成；SetForegroundWindow 后拿到前台 = {}", win::foreground_is(hwnd)));
    } else {
        tlog("show 后 2 秒内未捕获 HWND");
    }
}

fn hide_panel() {
    HIDE_FLAG.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(200));
}

// ---------------------------------------------------------------------------
// 运行时间轴（driver 线程）
// ---------------------------------------------------------------------------
fn run_timeline(deadline: Instant, start_cursor: (i32, i32)) {
    // 步骤 1：show + 稳定 3 秒 → 显示态内存
    tlog("[步骤1] show 面板，稳定 3 秒后采样显示态内存…");
    show_and_focus();
    if wait_hwnd(deadline).is_none() {
        tlog("FATAL 未取到面板 HWND，无法继续");
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    }
    if !sleepy(Duration::from_millis(3000), deadline) {
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    }
    let shown = perf::sample();
    tlog(&format!(
        "[步骤1] 显示态内存：工作集 {} KB（{:.1} MB），私有 {} KB（{:.1} MB）",
        shown.working_set_bytes / 1024,
        shown.working_set_bytes as f64 / 1048576.0,
        shown.private_bytes / 1024,
        shown.private_bytes as f64 / 1048576.0
    ));
    save_results(|r| {
        r.shown_ws = shown.working_set_bytes;
        r.shown_priv = shown.private_bytes;
    });

    // 步骤 2：滚动 3 轮 x 2 秒
    let mut scroll: Vec<(u32, f64, f64)> = Vec::new();
    for round in 1..=3u32 {
        REDRAW_COUNT.store(0, Ordering::SeqCst);
        let cpu_a = perf::sample();
        SCROLL_CMD.store(1, Ordering::SeqCst);
        tlog(&format!("[滚动] 第 {} 次开始（2 秒，16ms/6px）", round));
        if !sleepy(Duration::from_millis(2400), deadline) {
            SCROLL_CMD.store(2, Ordering::SeqCst);
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        SCROLL_CMD.store(2, Ordering::SeqCst);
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

    // 步骤 3：唤出延迟 5 次
    let mut delays: Vec<u64> = Vec::new();
    for i in 1..=5u32 {
        hide_panel();
        if !sleepy(Duration::from_millis(1000), deadline) {
            break;
        }
        SHOW_FLAG.store(true, Ordering::SeqCst);
        if !sleepy(Duration::from_millis(500), deadline) {
            break;
        }
        let sq = SHOW_QPC.load(Ordering::SeqCst);
        let rq = REDRAW_QPC.load(Ordering::SeqCst);
        if rq != 0 && rq >= sq {
            let us = qpc_delta_us(sq, rq);
            delays.push(us);
            tlog(&format!("[步骤3] 第 {} 次唤出延迟 = {} us（{} ms）", i, us, us / 1000));
        } else {
            tlog(&format!("[步骤3] 第 {} 次未捕获 RedrawRequested", i));
        }
    }
    let mut sorted = delays.clone();
    sorted.sort_unstable();
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0);
    let maxv = sorted.last().copied().unwrap_or(0);
    tlog(&format!(
        "[步骤3] 5 次延迟（us）= {:?}，中位数 {} us（{} ms），最大 {} us（{} ms）",
        delays, median, median / 1000, maxv, maxv / 1000
    ));
    save_results(|r| r.delays_us = delays.clone());

    // 步骤 4：最终 hide + 3 秒 → 隐藏态内存
    hide_panel();
    // 鼠标移回起点，避免悬停在面板原位置
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(start_cursor.0, start_cursor.1);
    }
    tlog("[步骤4] 面板已隐藏，静置 3 秒后采样隐藏态内存…");
    if !sleepy(Duration::from_millis(3000), deadline) {
        QUIT_FLAG.store(true, Ordering::SeqCst);
        return;
    }
    let hidden = perf::sample();
    tlog(&format!(
        "[步骤4] 隐藏态内存：工作集 {} KB（{:.1} MB），私有 {} KB（{:.1} MB）",
        hidden.working_set_bytes / 1024,
        hidden.working_set_bytes as f64 / 1048576.0,
        hidden.private_bytes / 1024,
        hidden.private_bytes as f64 / 1048576.0
    ));
    save_results(|r| {
        r.hidden_ws = hidden.working_set_bytes;
        r.hidden_priv = hidden.private_bytes;
    });

    tlog("[步骤5] 请求退出事件循环");
    QUIT_FLAG.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------
fn real_main() -> i32 {
    // 固定软件渲染：必须在 Slint 初始化之前设置
    std::env::set_var("SLINT_BACKEND", "winit-software");

    println!("=== A1 探针 B：200 个真实 PNG 图标（软件渲染，pid={}）===", std::process::id());

    // 1. 门控（不创建任何窗口/托盘）
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());
    let _ = qpc_freq();
    let start_cursor = win::cursor_pos();
    let fg_class = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
    tlog(&format!("放行时前台类名=\"{}\"", fg_class));

    // 2. 面板（先隐藏）
    let panel = ProbePanel::new().expect("ProbePanel::new");
    let _ = panel.hide();
    tlog("面板已创建并 hide()");
    let (sw, sh) = unsafe {
        (
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
            ),
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
            ),
        )
    };
    panel.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(
        (sw - 720) / 2,
        (sh - 520) / 2,
    )));

    // 3. 网格数据：200 条目 → 25 行 x 8 列；10 张 256px PNG 循环，每条目独立 load_from_path
    let t_load = Instant::now();
    let mut loaded = 0usize;
    let mut load_err: Option<String> = None;
    let mut rows: Vec<IconRow> = Vec::with_capacity(25);
    for r in 0..25u32 {
        let mut cells: Vec<IconEntry> = Vec::with_capacity(8);
        for c in 0..8u32 {
            let i = r * 8 + c;
            let path = format!("{}/{}", ICON_DIR, ICON_FILES[(i % 10) as usize]);
            let icon = match slint::Image::load_from_path(std::path::Path::new(&path)) {
                Ok(img) => {
                    loaded += 1;
                    img
                }
                Err(e) => {
                    if load_err.is_none() {
                        load_err = Some(format!("{}: {:?}", path, e));
                    }
                    slint::Image::default()
                }
            };
            cells.push(IconEntry { name: format!("item-{:03}", i).into(), icon });
        }
        rows.push(IconRow { cells: ModelRc::new(Rc::new(VecModel::from(cells))) });
    }
    panel.set_rows(ModelRc::new(Rc::new(VecModel::from(rows))));
    tlog(&format!(
        "网格数据已注入：25 行 x 8 列 = 200 条目；load_from_path 成功 {} 次，耗时 {} ms，错误 {:?}",
        loaded,
        t_load.elapsed().as_millis(),
        load_err
    ));

    // 4. 托盘（保证 hide 后事件循环继续运行）
    let tray = DockTray::new().expect("DockTray::new");
    tray.on_tray_clicked(|| {
        tlog("托盘 clicked");
    });

    // 5. winit 事件：RedrawRequested 计数 + 首个 QPC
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

    // 6. 主线程 Timer：抓 HWND、消费 flag、滚动命令
    let timer = slint::Timer::default();
    let panel_t = panel.as_weak();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
        if PANEL_HWND.load(Ordering::SeqCst) == 0 {
            if let Some(p) = panel_t.upgrade() {
                let h = hwnd_of(p.window());
                if h != 0 {
                    PANEL_HWND.store(h, Ordering::SeqCst);
                    tlog(&format!("面板 HWND 已捕获 = {:#x}", h as usize));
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
                    *slot.borrow_mut() = None;
                });
            }
            _ => {}
        }
        if QUIT_FLAG.swap(false, Ordering::SeqCst) {
            tlog("Timer：quit_event_loop");
            slint::quit_event_loop().ok();
        }
    });

    // 7. driver 线程（时间轴上限 60 秒）
    let driver = {
        let deadline = Instant::now() + Duration::from_secs(60);
        std::thread::spawn(move || {
            tlog("driver 启动：运行阶段上限 60 秒");
            run_timeline(deadline, start_cursor);
        })
    };

    // 8. 事件循环
    let _ = slint::run_event_loop();
    let _ = driver.join();

    // 9. 汇总
    tlog("事件循环已退出，打印汇总");
    if let Ok(slot) = RESULTS.lock() {
        if let Some(r) = slot.as_ref() {
            println!("=== 汇总（软件渲染 + 200 个 256px PNG 图标，显示 64x64）===");
            println!(
                "内存-显示态:   工作集 {:.1} MB，私有 {:.1} MB（对照纯色方块: 27.3 / 6.7 MB）",
                r.shown_ws as f64 / 1048576.0,
                r.shown_priv as f64 / 1048576.0
            );
            println!(
                "内存-隐藏态:   工作集 {:.1} MB，私有 {:.1} MB（方案第 1 节目标: 隐藏态私有 <= 20 MB）",
                r.hidden_ws as f64 / 1048576.0,
                r.hidden_priv as f64 / 1048576.0
            );
            if !r.delays_us.is_empty() {
                let mut v = r.delays_us.clone();
                v.sort_unstable();
                let med = v[v.len() / 2];
                println!(
                    "唤出延迟（us）: {:?}；中位数 {} us（{} ms）；最大 {} us（{} ms）（对照纯色方块中位 5.6 ms）",
                    r.delays_us, med, med / 1000, v[v.len() - 1], v[v.len() - 1] / 1000
                );
            }
            if !r.scroll.is_empty() {
                let mut sf = r.scroll.iter().map(|s| s.0).collect::<Vec<_>>();
                sf.sort_unstable();
                let mut si = r.scroll.iter().map(|s| s.1).collect::<Vec<_>>();
                si.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let mut sc = r.scroll.iter().map(|s| s.2).collect::<Vec<_>>();
                sc.sort_by(|a, b| a.partial_cmp(b).unwrap());
                println!(
                    "滚动（3 次中位数）: 帧数 {} / 2 秒，平均帧间隔 {:.2} ms，CPU 增量 {:.3} 秒；各次={:?}（对照纯色方块: 125 帧、0.078 秒）",
                    sf[sf.len() / 2], si[si.len() / 2], sc[sc.len() / 2], r.scroll
                );
            }
        }
    }
    tlog("EXIT");
    0
}

fn main() {
    std::process::exit(real_main());
}
