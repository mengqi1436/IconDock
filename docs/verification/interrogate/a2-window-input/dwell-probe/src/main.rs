// A2 探针 3：顶边热区"停留 200 毫秒才触发"的计时验证。
// 热区窗口同 G1 路 A（Slint no-frame + 置顶 + 透明 + TouchArea has-hover）。
// 实现：entered 记时间戳并重置状态；20ms 主线程 Timer 检查"仍在热区 && 距进入 >= 200ms"
// 满足才把触发计数 +1；exited 置 LEFT 阻断。
// 时间轴：SetCursorPos 到屏幕中间 → 移到热区中心 (sw/2, 1) → 停留 0/100/250ms → 移回中间。
// 期望：0ms 与 100ms 不触发，250ms 恰好触发一次。
// 门控失败打印 "BLOCKED: user active" 并以退出码 3 结束。

use slint::winit_030::EventResult;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

slint::include_modules!();

// ---------------------------------------------------------------------------
// 共享状态
// ---------------------------------------------------------------------------
static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static ENTER_MS: AtomicU64 = AtomicU64::new(0); // 相对 T0 的毫秒；0=从未进入
static LEFT: AtomicBool = AtomicBool::new(true);
static FIRED: AtomicBool = AtomicBool::new(false);
static TRIGGER: AtomicU32 = AtomicU32::new(0);
static ENTER_COUNT: AtomicU32 = AtomicU32::new(0);
static EXIT_COUNT: AtomicU32 = AtomicU32::new(0);
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    T0.get().map(|t| t.elapsed().as_millis() as u64).unwrap_or(0)
}

fn tlog(msg: &str) {
    let t = now_ms();
    println!("[t={:>6} ms] {}", t, msg);
}

// ---------------------------------------------------------------------------
// Win32 封装（门控 + 鼠标）
// ---------------------------------------------------------------------------
mod win {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect,
        GetWindowThreadProcessId, SetCursorPos, SM_CXSCREEN, SM_CYSCREEN,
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

    pub fn screen_size() -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn set_cursor(x: i32, y: i32) -> bool {
        unsafe { SetCursorPos(x, y).is_ok() }
    }

    fn classname(hwnd: HWND) -> String {
        unsafe {
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn foreground_classname() -> Option<String> {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return None;
            }
            Some(classname(h))
        }
    }

    pub fn foreground_is_fullscreen() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return false;
            }
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            r == mi.rcMonitor
        }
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

    pub fn _unused_process_name(_: PWSTR) {}
}

// ---------------------------------------------------------------------------
// 门控 v3（G1 同款五条件）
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
            reset_reason = Some(format!("前台进程为提升权限（类名 {}）", cls));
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
            println!(
                "[gate] 五项条件连续满足 45 秒，通过门控（放行时前台类名={}，全屏={}，提升={})",
                cls,
                win::foreground_is_fullscreen(),
                win::foreground_is_elevated()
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
// 主流程
// ---------------------------------------------------------------------------
fn real_main() -> i32 {
    println!("=== A2 探针3 热区停留阈值（pid={}）===", std::process::id());
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());

    let (sw, sh) = win::screen_size();
    let start_cursor = win::cursor_pos();
    tlog(&format!("起始鼠标 ({},{})，屏幕 {}x{}", start_cursor.0, start_cursor.1, sw, sh));

    if let Err(e) = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .select()
    {
        tlog(&format!("FATAL BackendSelector 失败: {:?}", e));
        return 2;
    }

    let edge = EdgeHotzone::new().expect("EdgeHotzone::new");
    let ax = sw / 3;
    let aw = sw / 3;
    edge.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(ax, 0)));
    edge.window().set_size(slint::WindowSize::Physical(slint::PhysicalSize::new(aw as u32, 2u32)));
    let _ = edge.show();
    tlog(&format!("热区窗口已 show：位置 ({},0) 尺寸 {}x2，热区中心 x={}", ax, aw, sw / 2));

    // entered：记录时间戳并重置计时状态
    edge.on_entered(|| {
        let n = ENTER_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
        ENTER_MS.store(now_ms(), Ordering::SeqCst);
        LEFT.store(false, Ordering::SeqCst);
        FIRED.store(false, Ordering::SeqCst);
        tlog(&format!("entered #{}（dwell 计时起点）", n));
    });
    edge.on_exited(|| {
        let n = EXIT_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
        LEFT.store(true, Ordering::SeqCst);
        tlog(&format!("exited #{}（dwell 计时阻断）", n));
    });

    // 20ms Timer：停留满 200ms 才把触发计数 +1
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(20), move || {
        let enter = ENTER_MS.load(Ordering::SeqCst);
        if enter > 0
            && !LEFT.load(Ordering::SeqCst)
            && !FIRED.load(Ordering::SeqCst)
            && now_ms().saturating_sub(enter) >= 200
        {
            FIRED.store(true, Ordering::SeqCst);
            let n = TRIGGER.fetch_add(1, Ordering::SeqCst) + 1;
            tlog(&format!("dwell 满足（距进入 {} ms >= 200ms）→ 触发 #{}", now_ms() - enter, n));
        }
        if QUIT_FLAG.swap(false, Ordering::SeqCst) {
            slint::quit_event_loop().ok();
        }
    });

    // driver：三段停留测试
    let driver = std::thread::spawn(move || {
        let cx = sw / 2;
        let cy = sh / 2;
        std::thread::sleep(Duration::from_millis(2500)); // 等窗口与事件循环就绪

        // 情形 1：停留 0ms（进入立即离开）
        win::set_cursor(cx, cy);
        std::thread::sleep(Duration::from_millis(600));
        let ok1 = win::set_cursor(cx, 1);
        let ok2 = win::set_cursor(cx, cy);
        std::thread::sleep(Duration::from_millis(700));
        tlog(&format!(
            "情形1 停留0ms: SetCursorPos 进入={} 离开={} TRIGGER={}（期望 0）",
            ok1, ok2,
            TRIGGER.load(Ordering::SeqCst)
        ));

        // 情形 2：停留 100ms
        let ok1 = win::set_cursor(cx, 1);
        std::thread::sleep(Duration::from_millis(100));
        let ok2 = win::set_cursor(cx, cy);
        std::thread::sleep(Duration::from_millis(700));
        tlog(&format!(
            "情形2 停留100ms: SetCursorPos 进入={} 离开={} TRIGGER={}（期望仍为 0，增量 0）",
            ok1, ok2,
            TRIGGER.load(Ordering::SeqCst)
        ));

        // 情形 3：停留 250ms
        let ok1 = win::set_cursor(cx, 1);
        std::thread::sleep(Duration::from_millis(250));
        let ok2 = win::set_cursor(cx, cy);
        std::thread::sleep(Duration::from_millis(700));
        tlog(&format!(
            "情形3 停留250ms: SetCursorPos 进入={} 离开={} TRIGGER={}（期望 1，增量 1）",
            ok1, ok2,
            TRIGGER.load(Ordering::SeqCst)
        ));

        win::set_cursor(start_cursor.0, start_cursor.1);
        tlog(&format!(
            "汇总: entered={} exited={} trigger={} 鼠标已恢复到 ({},{})",
            ENTER_COUNT.load(Ordering::SeqCst),
            EXIT_COUNT.load(Ordering::SeqCst),
            TRIGGER.load(Ordering::SeqCst),
            start_cursor.0, start_cursor.1
        ));
        QUIT_FLAG.store(true, Ordering::SeqCst);
    });

    tlog("进入 run_event_loop()");
    let loop_result = slint::run_event_loop();
    tlog("EVENT_LOOP_EXITED");

    let _ = driver.join();
    let _ = loop_result;
    tlog(&format!(
        "最终: entered={} exited={} trigger={}",
        ENTER_COUNT.load(Ordering::SeqCst),
        EXIT_COUNT.load(Ordering::SeqCst),
        TRIGGER.load(Ordering::SeqCst)
    ));
    tlog("EXIT");
    0
}

fn main() {
    std::process::exit(real_main());
}
