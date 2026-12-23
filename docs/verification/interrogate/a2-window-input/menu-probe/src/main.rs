// A2 探针 2：面板自身的弹出菜单是否导致失焦、关闭菜单后面板能否拿回前台。
// 验证 IconDock 方案 7.2 的前提："面板因为自己的弹出菜单、文件对话框而失焦时不隐藏，
// 靠一个自有弹出物计数"。本探针为观察模式：Focused(false) 只计数不自动 hide，
// 另设 AUTO_HIDE 阶段模拟方案"无计数失焦即隐藏"的后果。
// 两种弹出方式：
//   阶段 1：Slint ContextMenuArea（编程式 show，产品用的路线）
//   阶段 2：直接 TrackPopupMenu（原生路线，同时开启 AUTO_HIDE 复现无计数后果）
// 门控失败打印 "BLOCKED: user active" 并以退出码 3 结束。

use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

slint::include_modules!();

// ---------------------------------------------------------------------------
// 共享状态
// ---------------------------------------------------------------------------
static FOCUS_LOST: AtomicU32 = AtomicU32::new(0);
static FOCUS_GAINED: AtomicU32 = AtomicU32::new(0);
static AUTO_HIDE: AtomicBool = AtomicBool::new(false);

static SHOW_FLAG: AtomicBool = AtomicBool::new(false);
static MENU_A_FLAG: AtomicBool = AtomicBool::new(false);
static MENU_B_FLAG: AtomicBool = AtomicBool::new(false);
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
static THREADS_EXIT: AtomicBool = AtomicBool::new(false);

static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn tlog(msg: &str) {
    let t = T0.get().map(|t| t.elapsed().as_millis()).unwrap_or(0);
    println!("[t={:>6} ms] {}", t, msg);
}

// ---------------------------------------------------------------------------
// Win32 封装
// ---------------------------------------------------------------------------
mod win {
    use std::time::Duration;
    use windows::core::{PWSTR, w};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::HMENU;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, OpenProcessToken,
        QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        LASTINPUTINFO, VIRTUAL_KEY, VK_ESCAPE, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, BringWindowToTop, CreatePopupMenu,
        DestroyMenu, EnumWindows, GetClassNameW, GetForegroundWindow, GetCursorPos,
        GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        SetCursorPos, SetForegroundWindow, TrackPopupMenu,
        MF_STRING, TPM_RIGHTBUTTON,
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
        unsafe { (windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN),
                  windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN)) }
    }

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn set_cursor(x: i32, y: i32) {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
    }

    pub fn send_key(vk: VIRTUAL_KEY, down: bool) {
        unsafe {
            let inp = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if down { Default::default() } else { KEYEVENTF_KEYUP },
                        ..Default::default()
                    },
                },
            };
            SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn tap_esc() {
        send_key(VK_ESCAPE, true);
        std::thread::sleep(Duration::from_millis(30));
        send_key(VK_ESCAPE, false);
    }

    pub fn foreground_hwnd() -> isize {
        unsafe { GetForegroundWindow().0 as isize }
    }

    pub fn hwnd_class(hwnd: isize) -> String {
        if hwnd == 0 {
            return "<无>".into();
        }
        unsafe {
            let mut buf = [0u16; 64];
            let n = GetClassNameW(HWND(hwnd as _), &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn is_visible(hwnd: isize) -> bool {
        hwnd != 0 && unsafe { IsWindowVisible(HWND(hwnd as _)) }.as_bool()
    }

    pub fn window_rect(hwnd: isize) -> RECT {
        unsafe {
            let mut r = RECT::default();
            let _ = GetWindowRect(HWND(hwnd as _), &mut r);
            r
        }
    }

    /// 前台窗口的类名（判定前台归属用）。
    pub fn foreground_classname() -> Option<String> {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return None;
            }
            Some(hwnd_class(h.0 as isize))
        }
    }

    /// 门控用：前台是否全屏（G1 同款）。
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

    /// 强制把窗口设为前台：ALT tap + AttachThreadInput。
    pub fn force_foreground(hwnd: isize) -> bool {
        unsafe {
            send_key(VK_MENU, true);
            std::thread::sleep(Duration::from_millis(20));
            send_key(VK_MENU, false);
            std::thread::sleep(Duration::from_millis(60));
            let h = HWND(hwnd as _);
            let fg = GetForegroundWindow();
            let mut pid = 0u32;
            let fg_thread = if fg.0.is_null() {
                GetCurrentThreadId()
            } else {
                GetWindowThreadProcessId(fg, Some(&mut pid))
            };
            let my = GetCurrentThreadId();
            let _ = BringWindowToTop(h);
            let attached = if fg_thread != my {
                AttachThreadInput(my, fg_thread, true).as_bool()
            } else {
                false
            };
            let ok = SetForegroundWindow(h).as_bool();
            if attached {
                AttachThreadInput(my, fg_thread, false);
            }
            ok
        }
    }

    /// 枚举本进程的 #32768 弹出菜单窗口，返回 (数量, 第一个的矩形)。
    pub fn enumerate_my_popup_menus() -> (usize, Option<RECT>) {
        unsafe {
            let mut found: Vec<isize> = Vec::new();
            let data = (&mut found as *mut Vec<isize>) as isize;
            let cb = Some(enumerate_menu_proc as unsafe extern "system" fn(HWND, LPARAM) -> windows::core::BOOL);
            let _ = EnumWindows(cb, LPARAM(data));
            let first_rect = found.first().and_then(|&h| {
                let mut r = RECT::default();
                GetWindowRect(HWND(h as _), &mut r).ok().map(|_| r)
            });
            (found.len(), first_rect)
        }
    }

    unsafe extern "system" fn enumerate_menu_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        unsafe {
            let list = lparam.0 as *mut Vec<isize>;
            if list.is_null() {
                return windows::core::BOOL(1);
            }
            let mut cls = [0u16; 32];
            let n = GetClassNameW(hwnd, &mut cls);
            if String::from_utf16_lossy(&cls[..n.max(0) as usize]) == "#32768" {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == std::process::id() {
                    (*list).push(hwnd.0 as isize);
                }
            }
            windows::core::BOOL(1)
        }
    }

    /// 创建原生弹出菜单（两个字符串项）。
    pub fn create_popup_menu() -> Option<isize> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            AppendMenuW(menu, MF_STRING, 101, w!("原生项 X")).ok()?;
            AppendMenuW(menu, MF_STRING, 102, w!("原生项 Y")).ok()?;
            Some(menu.0 as isize)
        }
    }

    pub fn destroy_popup_menu(hmenu: isize) {
        unsafe {
            let _ = DestroyMenu(HMENU(hmenu as _));
        }
    }

    /// TrackPopupMenu：阻塞显示，返回用户是否选中（本探针只关心窗口行为）。
    pub fn track_popup_menu(hmenu: isize, x: i32, y: i32, owner: isize) -> bool {
        unsafe {
            TrackPopupMenu(
                HMENU(hmenu as _),
                TPM_RIGHTBUTTON,
                x, y,
                None,
                HWND(owner as _),
                None,
            )
            .as_bool()
        }
    }

    pub fn process_name(hwnd: isize) -> String {
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid));
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                .ok()
                .and_then(|ph| {
                    let mut buf = [0u16; 512];
                    let mut len = buf.len() as u32;
                    QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                        .ok()
                        .map(|_| {
                            let _ = CloseHandle(ph);
                            String::from_utf16_lossy(&buf[..len as usize])
                        })
                })
                .unwrap_or_else(|| format!("pid{}", pid))
        }
    }
}

// 从 raw-window-handle 拿 HWND（isize）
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
    println!("=== A2 探针2 菜单失焦（pid={}）===", std::process::id());
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());

    let (sw, sh) = win::screen_size();
    let start_cursor = win::cursor_pos();

    if let Err(e) = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .select()
    {
        tlog(&format!("FATAL BackendSelector 失败: {:?}", e));
        return 2;
    }

    let panel = ProbePanel::new().expect("ProbePanel::new");
    let _ = panel.hide();
    panel.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(
        (sw - 720) / 2,
        (sh - 520) / 2,
    )));
    tlog("面板已创建并 hide()（观察模式：Focused(false) 不自动 hide，除 AUTO_HIDE 阶段）");

    // Focused 事件挂钩（观察 + AUTO_HIDE 模拟）
    let panel_weak = panel.as_weak();
    panel.window().on_winit_window_event(move |_win, event| {
        if let slint::winit_030::winit::event::WindowEvent::Focused(focused) = event {
            if *focused {
                let n = FOCUS_GAINED.fetch_add(1, Ordering::SeqCst) + 1;
                tlog(&format!("winit WindowEvent::Focused(true) #{}", n));
            } else {
                let n = FOCUS_LOST.fetch_add(1, Ordering::SeqCst) + 1;
                let auto = AUTO_HIDE.load(Ordering::SeqCst);
                tlog(&format!(
                    "winit WindowEvent::Focused(false) #{}{}",
                    n,
                    if auto { " → AUTO_HIDE 生效 → hide()" } else { "（观察模式，不 hide）" }
                ));
                if auto {
                    if let Some(p) = panel_weak.upgrade() {
                        let _ = p.window().hide();
                    }
                }
            }
        }
        EventResult::Propagate
    });

    // 原生菜单（阶段 2 用）
    let native_menu = win::create_popup_menu();
    tlog(&format!(
        "原生 TrackPopupMenu 菜单已创建 = {}",
        native_menu.is_some()
    ));

    // Timer：消费 flag
    let timer = slint::Timer::default();
    let panel_t = panel.as_weak();
    let native_menu_isize = native_menu.unwrap_or(0);
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
        if SHOW_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(p) = panel_t.upgrade() {
                let _ = p.show();
                let h = hwnd_of(p.window());
                PANEL_HWND.store(h, Ordering::SeqCst);
                let ok = win::force_foreground(h);
                tlog(&format!(
                    "Timer：panel.show() + force_foreground = {}，HWND={:#x}",
                    ok, h as usize
                ));
            }
        }
        if MENU_A_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(p) = panel_t.upgrade() {
                tlog("Timer：ContextMenuArea.show() 开始调用（Slint 编程式弹出）");
                p.invoke_open_menu_at(360.0, 260.0);
                tlog("Timer：ContextMenuArea.show() 已返回");
            }
        }
        if MENU_B_FLAG.swap(false, Ordering::SeqCst) {
            if native_menu_isize != 0 {
                let h = PANEL_HWND.load(Ordering::SeqCst);
                let r = win::window_rect(h);
                let cx = (r.left + r.right) / 2;
                let cy = (r.top + r.bottom) / 2;
                tlog("Timer：TrackPopupMenu 开始调用（阻塞式原生弹出）");
                let picked = win::track_popup_menu(native_menu_isize, cx, cy, h);
                tlog(&format!("Timer：TrackPopupMenu 已返回 picked={}", picked));
            }
        }
        if QUIT_FLAG.swap(false, Ordering::SeqCst) {
            tlog("Timer：请求退出事件循环");
            slint::quit_event_loop().ok();
        }
    });

    // driver：按时间轴驱动验证
    let driver = std::thread::spawn(move || {
        // 1. show + 前台确认
        SHOW_FLAG.store(true, Ordering::SeqCst);
        let mut panel_hwnd = 0isize;
        let mut visible = false;
        for _ in 0..60 {
            panel_hwnd = PANEL_HWND.load(Ordering::SeqCst);
            if panel_hwnd != 0 && win::is_visible(panel_hwnd) {
                visible = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !visible {
            tlog("FATAL：面板未能显示，终止");
            QUIT_FLAG.store(true, Ordering::SeqCst);
            return;
        }
        let mut fg_ok = false;
        for _ in 0..60 {
            if win::foreground_hwnd() == panel_hwnd {
                fg_ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        tlog(&format!(
            "基线：面板可见={} 前台确认={} FOCUS_LOST={} FOCUS_GAINED={}",
            visible, fg_ok,
            FOCUS_LOST.load(Ordering::SeqCst),
            FOCUS_GAINED.load(Ordering::SeqCst)
        ));

        // ===== 阶段 1：ContextMenuArea =====
        tlog("—— 阶段1：ContextMenuArea.show() ——");
        let base_lost = FOCUS_LOST.load(Ordering::SeqCst);
        let base_gained = FOCUS_GAINED.load(Ordering::SeqCst);
        MENU_A_FLAG.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1000));
        let (n_menu, rect) = win::enumerate_my_popup_menus();
        let fg = win::foreground_hwnd();
        let fg_cls = win::foreground_classname().unwrap_or_default();
        tlog(&format!(
            "阶段1 菜单打开期间: #32768数量={} rect={} 前台hwnd={:#x} 前台类名={} 前台是面板={} 前台是菜单窗口={}",
            n_menu,
            rect.map(|r| format!("({},{})-({},{})", r.left, r.top, r.right, r.bottom)).unwrap_or_else(|| "无".into()),
            fg as usize,
            fg_cls,
            fg == panel_hwnd,
            fg_cls == "#32768"
        ));
        let lost_now = FOCUS_LOST.load(Ordering::SeqCst);
        let gained_now = FOCUS_GAINED.load(Ordering::SeqCst);
        tlog(&format!(
            "阶段1 Focused 事件: FOCUS_LOST {}→{}（新增 {}）FOCUS_GAINED {}→{}（新增 {}）",
            base_lost, lost_now, lost_now - base_lost,
            base_gained, gained_now, gained_now - base_gained
        ));

        // 关闭菜单（Esc）
        win::tap_esc();
        tlog("阶段1 已发送 Esc 关闭菜单");
        std::thread::sleep(Duration::from_millis(900));
        let (n_after, _) = win::enumerate_my_popup_menus();
        let fg2 = win::foreground_hwnd();
        let lost_after = FOCUS_LOST.load(Ordering::SeqCst);
        let gained_after = FOCUS_GAINED.load(Ordering::SeqCst);
        tlog(&format!(
            "阶段1 关闭后: #32768数量={}（期望0）前台hwnd={:#x} 前台回到面板={} FOCUS_LOST={} FOCUS_GAINED={}（关闭后新增 gained {}）面板可见={}",
            n_after,
            fg2 as usize,
            fg2 == panel_hwnd,
            lost_after,
            gained_after,
            gained_after - gained_now,
            win::is_visible(panel_hwnd)
        ));

        // ===== 阶段 2：TrackPopupMenu + AUTO_HIDE =====
        tlog("—— 阶段2：TrackPopupMenu（AUTO_HIDE=模拟方案无计数失焦即隐藏）——");
        // 若前台已丢失，重新拿前台
        if win::foreground_hwnd() != panel_hwnd || !win::is_visible(panel_hwnd) {
            if !win::is_visible(panel_hwnd) {
                // AUTO_HIDE 未开，面板不应被 hide；保险起见重新 show
                SHOW_FLAG.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(600));
                panel_hwnd = PANEL_HWND.load(Ordering::SeqCst);
            }
            let ok = win::force_foreground(panel_hwnd);
            std::thread::sleep(Duration::from_millis(300));
            tlog(&format!("阶段2 前置：重新 force_foreground = {}", ok));
        }
        AUTO_HIDE.store(true, Ordering::SeqCst);
        let base_lost2 = FOCUS_LOST.load(Ordering::SeqCst);
        let base_gained2 = FOCUS_GAINED.load(Ordering::SeqCst);
        MENU_B_FLAG.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1000));
        let (n_menu2, rect2) = win::enumerate_my_popup_menus();
        let fg3 = win::foreground_hwnd();
        let fg_cls3 = win::foreground_classname().unwrap_or_default();
        let lost3 = FOCUS_LOST.load(Ordering::SeqCst);
        let gained3 = FOCUS_GAINED.load(Ordering::SeqCst);
        tlog(&format!(
            "阶段2 菜单打开期间: #32768数量={} rect={} 前台类名={} 前台是面板={} 前台是菜单窗口={} 面板可见={}（不可见=方案无计数时面板已被隐藏）FOCUS_LOST {}→{}（新增 {}）",
            n_menu2,
            rect2.map(|r| format!("({},{})-({},{})", r.left, r.top, r.right, r.bottom)).unwrap_or_else(|| "无".into()),
            fg_cls3,
            fg3 == panel_hwnd,
            fg_cls3 == "#32768",
            win::is_visible(panel_hwnd),
            base_lost2, lost3, lost3 - base_lost2
        ));
        let _ = (gained3, base_gained2);

        win::tap_esc();
        tlog("阶段2 已发送 Esc 关闭菜单");
        std::thread::sleep(Duration::from_millis(900));
        let (n_after2, _) = win::enumerate_my_popup_menus();
        let fg4 = win::foreground_hwnd();
        let lost4 = FOCUS_LOST.load(Ordering::SeqCst);
        let gained4 = FOCUS_GAINED.load(Ordering::SeqCst);
        tlog(&format!(
            "阶段2 关闭后: #32768数量={} 前台类名={} 前台回到面板={} FOCUS_LOST={} FOCUS_GAINED={}（关闭后新增 gained {}）面板可见={}",
            n_after2,
            win::foreground_classname().unwrap_or_default(),
            fg4 == panel_hwnd,
            lost4,
            gained4,
            gained4 - gained3,
            win::is_visible(panel_hwnd)
        ));
        AUTO_HIDE.store(false, Ordering::SeqCst);

        // 恢复鼠标
        win::set_cursor(start_cursor.0, start_cursor.1);
        tlog(&format!(
            "汇总(quit 前): focus_lost={} focus_gained={} 起始鼠标已恢复 ({},{})",
            FOCUS_LOST.load(Ordering::SeqCst),
            FOCUS_GAINED.load(Ordering::SeqCst),
            start_cursor.0, start_cursor.1
        ));
        if native_menu_isize != 0 {
            win::destroy_popup_menu(native_menu_isize);
        }
        THREADS_EXIT.store(true, Ordering::SeqCst);
        QUIT_FLAG.store(true, Ordering::SeqCst);
    });

    tlog("进入 run_event_loop()");
    let loop_result = slint::run_event_loop();
    tlog("EVENT_LOOP_EXITED");

    THREADS_EXIT.store(true, Ordering::SeqCst);
    let _ = driver.join();
    let _ = loop_result;
    tlog("EXIT");
    0
}

fn main() {
    std::process::exit(real_main());
}
