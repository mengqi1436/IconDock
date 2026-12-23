// A2 探针 1：全屏检测判定矩阵（按 IconDock 方案 7.4 的三条规则实现 is_fullscreen）。
// 创建四个测试窗口逐一判定：
//   (a) 普通带标题栏窗口 SW_MAXIMIZE       → 期望 否
//   (b) WS_POPUP 无边框，矩形=整个屏幕     → 期望 是
//   (c) WS_POPUP 无边框，矩形=屏幕减任务栏 → 期望 否（窗口化全屏）
//   (d) WS_POPUP|WS_THICKFRAME，矩形=整个屏幕 → 按方案规则应为 否；但语义上它是铺满屏幕
//       的无边框窗口，本应判"是"——此处验证规则 2 是否存在误放行
// 流程：用户空闲门控（同 G1 探针 v3）→ 记录真实前台判定 → 依次创建/置前台/判定/隐藏 → 退出。
// 门控失败打印 "BLOCKED: user active" 并以退出码 3 结束。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// 计时与日志
// ---------------------------------------------------------------------------
static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn tlog(msg: &str) {
    let t = T0.get().map(|t| t.elapsed().as_millis()).unwrap_or(0);
    println!("[t={:>6} ms] {}", t, msg);
}

// ---------------------------------------------------------------------------
// Win32 封装（门控与窗口工具，从 G1 探针精简）
// ---------------------------------------------------------------------------
mod win {
    use std::time::Duration;
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, OpenProcessToken,
        QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        LASTINPUTINFO, VIRTUAL_KEY, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CreateWindowExW, DefWindowProcW, GetClassNameW,
        GetForegroundWindow, GetSystemMetrics, GetWindowLongW,
        GetWindowRect, GetWindowThreadProcessId, RegisterClassW, SetForegroundWindow,
        ShowWindow, SHOW_WINDOW_CMD, SM_CYSCREEN, SM_CXSCREEN, SW_HIDE, SW_MAXIMIZE, SW_SHOW,
        WINDOW_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_THICKFRAME,
        GWL_STYLE, SPI_GETWORKAREA, SystemParametersInfoW,
    };

    /// 用户空闲毫秒数（自最后一次键盘/鼠标输入）。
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

    /// 任务栏高度 = 屏幕高 - 工作区高（单显示器、任务栏在底部时成立）。
    pub fn taskbar_height() -> i32 {
        unsafe {
            let mut work = RECT::default();
            let ok = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut work as *mut RECT as *mut core::ffi::c_void),
                Default::default(),
            )
            .is_ok();
            let sh = GetSystemMetrics(SM_CYSCREEN);
            if ok {
                sh - (work.bottom - work.top)
            } else {
                48
            }
        }
    }

    /// 目标是否为 shell 桌面窗口（GetShellWindow / GetDesktopWindow）。
    pub fn is_shell_or_desktop(hwnd: HWND) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, GetShellWindow};
        unsafe { hwnd == GetShellWindow() || hwnd == GetDesktopWindow() }
    }

    pub fn classname(hwnd: HWND) -> String {
        unsafe {
            let mut buf = [0u16; 128];
            let n = GetClassNameW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn window_text(hwnd: HWND) -> String {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
        unsafe {
            let mut buf = [0u16; 128];
            let n = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn process_name(hwnd: HWND) -> String {
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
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

    pub fn window_rect(hwnd: HWND) -> RECT {
        unsafe {
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            r
        }
    }

    pub fn window_style(hwnd: HWND) -> u32 {
        unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 }
    }

    pub fn monitor_rect(hwnd: HWND) -> RECT {
        unsafe {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut mi);
            mi.rcMonitor
        }
    }

    /// 前台窗口是否为全屏窗口（门控用，G1 同款：仅矩形比较 + 排除 shell）。
    pub fn foreground_is_fullscreen() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            if win::is_shell_or_desktop(h) {
                return false;
            }
            let cls = classname(h);
            if cls == "Shell_TrayWnd" || cls == "Progman" {
                return false;
            }
            let r = window_rect(h);
            r == monitor_rect(h)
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

    /// 前台进程是否以提升（管理员）权限运行（G1 同款）。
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

    // 手柄输入基线（G1 同款）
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

    fn send_key(vk: VIRTUAL_KEY, down: bool) {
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

    /// 强制把窗口设为前台：ALT tap 换取前台权限 + AttachThreadInput。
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

    pub fn foreground_hwnd() -> isize {
        unsafe { GetForegroundWindow().0 as isize }
    }

    pub fn show(hwnd: isize, cmd: i32) {
        unsafe {
            ShowWindow(HWND(hwnd as _), SHOW_WINDOW_CMD(cmd));
        }
    }

    pub const SW_SHOW_CMD: i32 = SW_SHOW.0;
    pub const SW_HIDE_CMD: i32 = SW_HIDE.0;
    pub const SW_MAXIMIZE_CMD: i32 = SW_MAXIMIZE.0;

    // 窗口类注册 + 创建（全部测试窗口共用一个 wndproc）
    unsafe extern "system" fn probe_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    pub fn create_test_window(title: &str, style: WINDOW_STYLE, x: i32, y: i32, w: i32, h: i32) -> Option<isize> {
        use std::sync::atomic::{AtomicBool, Ordering};
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            let class_name = w!("A2FsProbeWnd");
            static REGISTERED: AtomicBool = AtomicBool::new(false);
            if !REGISTERED.load(Ordering::SeqCst) {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(probe_proc),
                    hInstance: hinstance.into(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                RegisterClassW(&wc);
                REGISTERED.store(true, Ordering::SeqCst);
            }
            let mut wbuf: Vec<u16> = title.encode_utf16().collect();
            wbuf.push(0);
            let hwnd = CreateWindowExW(
                Default::default(),
                class_name,
                PCWSTR(wbuf.as_ptr()),
                style,
                x, y, w, h,
                None, None, Some(hinstance.into()), None,
            )
            .ok()?;
            Some(hwnd.0 as isize)
        }
    }

    pub const STYLE_OVERLAPPEDWINDOW: u32 = WS_OVERLAPPEDWINDOW.0;
    pub const STYLE_POPUP: u32 = WS_POPUP.0;
    pub const STYLE_POPUP_THICKFRAME: u32 = WS_POPUP.0 | WS_THICKFRAME.0;
    pub const WS_CAPTION_BIT: u32 = windows::Win32::UI::WindowsAndMessaging::WS_CAPTION.0;
    pub const WS_THICKFRAME_BIT: u32 = WS_THICKFRAME.0;
}

// ---------------------------------------------------------------------------
// 方案 7.4 的 is_fullscreen：忠实实现三条规则，返回 (判定, 依据)
//   规则 1：桌面、任务栏、自家窗口 → 否（本探针无自家常驻窗口，集合为空）
//   规则 2：矩形 == 所在显示器矩形时，带标题栏(WS_CAPTION)或可调边框(WS_THICKFRAME) → 否
//   规则 3：进程名在排除列表 → 否（探针中排除列表为空）
// ---------------------------------------------------------------------------
fn is_fullscreen(hwnd: isize) -> (bool, String) {
    if hwnd == 0 {
        return (false, "无窗口".into());
    }
    let h = windows::Win32::Foundation::HWND(hwnd as _);
    // —— 规则 1
    if win::is_shell_or_desktop(h) {
        return (false, "规则1: GetShellWindow/GetDesktopWindow 桌面窗口".into());
    }
    let cls = win::classname(h);
    if cls == "Shell_TrayWnd" {
        return (false, "规则1: 类名 Shell_TrayWnd（任务栏）".into());
    }
    if cls == "Progman" {
        return (false, "规则1: 类名 Progman".into());
    }
    // （自家窗口集合为空；规则 3 排除列表为空）
    // —— 规则 2
    let wr = win::window_rect(h);
    let mr = win::monitor_rect(h);
    let rect_eq = wr == mr;
    let style = win::window_style(h);
    let has_caption = style & win::WS_CAPTION_BIT != 0;
    let has_thickframe = style & win::WS_THICKFRAME_BIT != 0;
    if !rect_eq {
        return (
            false,
            format!(
                "矩形不等于显示器矩形（rect=({},{})-({},{})，mon=({},{})-({},{})），规则2 不适用 → 非全屏",
                wr.left, wr.top, wr.right, wr.bottom, mr.left, mr.top, mr.right, mr.bottom
            ),
        );
    }
    if has_caption || has_thickframe {
        return (
            false,
            format!(
                "矩形等于显示器矩形，但 style={:#x} WS_CAPTION={} WS_THICKFRAME={} → 规则2 判非全屏",
                style, has_caption, has_thickframe
            ),
        );
    }
    (
        true,
        format!(
            "矩形等于显示器矩形且无标题栏无边框（style={:#x}）→ 规则2 判全屏",
            style
        ),
    )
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
// 主流程
// ---------------------------------------------------------------------------
fn real_main() -> i32 {
    println!("=== A2 探针1 全屏判定矩阵（pid={}）===", std::process::id());
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());

    let (sw, sh) = win::screen_size();
    let tb = win::taskbar_height();
    tlog(&format!("屏幕 {}x{}，工作区推算任务栏高度 {}，屏幕减任务栏窗口高 {}", sw, sh, tb, sh - tb));

    // 记录此刻真实前台的判定（门控刚放行、未创建任何窗口）
    let real_fg = win::foreground_hwnd();
    if real_fg != 0 {
        let h = windows::Win32::Foundation::HWND(real_fg as _);
        tlog(&format!(
            "真实前台: hwnd={:#x} class={} title=\"{}\" proc={}",
            real_fg as usize,
            win::classname(h),
            win::window_text(h),
            win::process_name(h)
        ));
        let (r, why) = is_fullscreen(real_fg);
        tlog(&format!("真实前台 is_fullscreen = {}（依据: {}）", r, why));
    } else {
        tlog("真实前台: 无前台窗口，is_fullscreen = false");
    }

    // 四个测试窗口：序号 → (描述, 样式, 宽, 高)
    struct Case {
        name: &'static str,
        title: &'static str,
        style: u32,
        maximize: bool,
        w: i32,
        h: i32,
        expect: &'static str,
    }
    let cases = [
        Case {
            name: "(a) 带标题栏窗口 SW_MAXIMIZE",
            title: "A2-FS-A normal-maximized",
            style: win::STYLE_OVERLAPPEDWINDOW,
            maximize: true,
            w: 800, h: 600,
            expect: "期望 否",
        },
        Case {
            name: "(b) WS_POPUP 无边框 矩形=整个屏幕",
            title: "A2-FS-B popup-fullscreen",
            style: win::STYLE_POPUP,
            maximize: false,
            w: sw, h: sh,
            expect: "期望 是",
        },
        Case {
            name: "(c) WS_POPUP 无边框 矩形=屏幕减任务栏（窗口化全屏）",
            title: "A2-FS-C popup-windowed-full",
            style: win::STYLE_POPUP,
            maximize: false,
            w: sw, h: sh - tb,
            expect: "期望 否",
        },
        Case {
            name: "(d) WS_POPUP|WS_THICKFRAME 无边框可缩放 矩形=整个屏幕",
            title: "A2-FS-D popup-thickframe-full",
            style: win::STYLE_POPUP_THICKFRAME,
            maximize: false,
            w: sw, h: sh,
            expect: "铺满屏幕的无边框窗口，按方案意图应为 是；按方案规则2字面应判 否（待验证）",
        },
    ];

    for c in &cases {
        // (a) 普通窗口居中创建；其余按指定尺寸铺
        let (x, y) = if c.maximize { ((sw - c.w) / 2, (sh - c.h) / 2) } else { (0, 0) };
        let hwnd = match win::create_test_window(c.title, windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(c.style), x, y, c.w, c.h) {
            Some(h) => h,
            None => {
                tlog(&format!("{} 创建失败", c.name));
                continue;
            }
        };
        tlog(&format!(
            "{} 已创建 hwnd={:#x} style={:#x} 尺寸 {}x{}",
            c.name, hwnd as usize, win::window_style(windows::Win32::Foundation::HWND(hwnd as _)), c.w, c.h
        ));
        win::show(hwnd, win::SW_SHOW_CMD);
        if c.maximize {
            win::show(hwnd, win::SW_MAXIMIZE_CMD);
            std::thread::sleep(Duration::from_millis(300));
        }
        std::thread::sleep(Duration::from_millis(150));

        // 置前台并确认
        let fg_ok = win::force_foreground(hwnd);
        std::thread::sleep(Duration::from_millis(200));
        let now_fg = win::foreground_hwnd();
        tlog(&format!(
            "{} force_foreground={} 前台确认(hwnd=={})={}",
            c.name, fg_ok, if now_fg == hwnd { "本窗口" } else { "别的窗口" }, now_fg == hwnd
        ));

        // 判定
        let (r, why) = is_fullscreen(if now_fg == hwnd { hwnd } else { hwnd });
        let wr = win::window_rect(windows::Win32::Foundation::HWND(hwnd as _));
        tlog(&format!(
            "{} is_fullscreen = {} [{}]（依据: {}；实际 rect=({},{})-({},{})）",
            c.name, r, c.expect, why, wr.left, wr.top, wr.right, wr.bottom
        ));
        win::show(hwnd, win::SW_HIDE_CMD);
        std::thread::sleep(Duration::from_millis(120));
    }

    tlog("判定矩阵完毕，即将退出");
    std::thread::sleep(Duration::from_millis(300));
    0
}

fn main() {
    std::process::exit(real_main());
}
