//! 直接操作窗口句柄的调用（取前台、系统背景、工具窗口样式等），由应用层在界面线程调用。
//! 句柄统一用 `isize` 传递，不把 Win32 类型暴露给上层。

use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, EnumWindows, GetClassNameW, GetForegroundWindow, GetPropW, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, LoadIconW, SendMessageW,
    SetForegroundWindow, SetPropW, SetWindowLongPtrW, ShowWindow, GWLP_HWNDPARENT, GWL_EXSTYLE,
    ICON_BIG, STYLESTRUCT, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WM_SETICON,
    WM_STYLECHANGING, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::sysinfo;
use icondock_core::platform::{PlatformError, PlatformResult};

/// 面板的系统背景材质。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backdrop {
    None,
    Mica,
    Acrylic,
}

/// 弹一个系统的错误提示框，置顶显示。发布版没有控制台，启动失败时如果不弹这个框，
/// 用户只会看到"托盘图标没出现"，什么线索都没有。只在这种不告诉用户就无从排查的地方用。
pub fn show_error_box(title: &str, message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    };
    unsafe {
        MessageBoxW(
            None,
            &windows::core::HSTRING::from(message),
            &windows::core::HSTRING::from(title),
            MB_ICONERROR | MB_OK | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

/// 把窗口设为前台窗口。面板 `show()` 后必须调它，否则键盘输入进不来，也不会触发失焦事件。
///
/// Windows 限制只有拥有前台的进程才能把别的窗口推到前台：从托盘或热区唤出时直接调会被拒，
/// 轻点一下 Alt 就能解除这个锁定再重试。不用 `AttachThreadInput` 强抢前台，免得干扰用户正在输入的窗口。
pub fn set_foreground_window(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let h = HWND(hwnd as _);
        if try_set_foreground(h) {
            return true;
        }
        // 模拟轻点一下 Alt 再松开
        let vk_menu = VK_MENU.0 as u8;
        keybd_event(vk_menu, 0, KEYBD_EVENT_FLAGS(0), 0);
        std::thread::sleep(Duration::from_millis(30));
        keybd_event(vk_menu, 0, KEYEVENTF_KEYUP, 0);
        std::thread::sleep(Duration::from_millis(60));
        let _ = SetForegroundWindow(h);
        std::thread::sleep(Duration::from_millis(120));
        GetForegroundWindow() == h
    }
}

unsafe fn try_set_foreground(hwnd: HWND) -> bool {
    SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd
}

/// 设置系统背景材质。系统版本不支持时返回错误，调用方改用自绘的半透明底色。
pub fn set_backdrop(hwnd: isize, backdrop: Backdrop) -> PlatformResult<()> {
    if hwnd == 0 {
        return Err(PlatformError::System("窗口句柄无效".to_owned()));
    }
    // Mica / Acrylic 只有 Windows 11 22H2（内部版本 22621）及以上才有
    if sysinfo::os_build_number() < 22621 {
        return Err(PlatformError::Unsupported(
            "系统背景需要 Windows 11 22H2（内部版本 22621）及以上".to_owned(),
        ));
    }
    // DWMSBT 枚举值：1 无材质，2 Mica，3 Acrylic
    let value: u32 = match backdrop {
        Backdrop::None => 1,
        Backdrop::Mica => 2,
        Backdrop::Acrylic => 3,
    };
    let result = unsafe {
        DwmSetWindowAttribute(
            HWND(hwnd as _),
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const u32 as *const core::ffi::c_void,
            4,
        )
    };
    result.map_err(|e| PlatformError::System(format!("设置系统背景失败：{e}")))
}

/// 把 exe 里编好的程序图标设成窗口的大图标（窗口要先显示出来，句柄有效后再调）。
///
/// Slint 建窗时只设小图标，图标属性写死时不会补设大图标，所以这里从 exe 资源里取多尺寸原图来设。
/// 工具窗口平时不显图标，面板保留这一步以便以后回到任务栏或 Alt+Tab。`WM_SETICON` 返回的是旧图标，
/// 没法用来判断成败，发出后只核对句柄与加载是否成功。
pub fn set_window_big_icon(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return false;
        };
        // 图标资源编号 1，对应 IconDock.rc
        let Ok(icon) = LoadIconW(
            Some(instance.into()),
            windows::core::PCWSTR(std::ptr::without_provenance(1)),
        ) else {
            return false;
        };
        if icon.0.is_null() {
            return false;
        }
        SendMessageW(
            HWND(hwnd as _),
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icon.0 as isize)),
        );
    }
    true
}

/// 把最小化的窗口还原成正常大小；句柄无效或本来就正常时返回 true。
/// 被 Win+Down 最小化过的窗口只调显示接口会缩成一条小横条，必须显式 `SW_RESTORE`。
pub fn ensure_restored(hwnd: isize) -> bool {
    if hwnd == 0 {
        return true;
    }
    unsafe {
        let h = HWND(hwnd as _);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        !IsIconic(h).as_bool()
    }
}

/// 永不显示的隐藏顶层窗口句柄，拿它当各窗口的属主用。
static DEFAULT_OWNER: AtomicIsize = AtomicIsize::new(0);

/// 藏显重估引发的失焦抑制截止时间。藏一下再显示会让界面库异步收到 `Focused(false)`，
/// 应用层靠 [`tool_window_reshow_active`] 区分这是自己藏显造成的，还是用户真点去了别处，
/// 防止面板刚唤出来就被这次假失焦自动藏掉。
static RESHOW_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

const RESHOW_SUPPRESSION_MS: u64 = 200;

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn arm_reshow_suppression() {
    RESHOW_UNTIL_MS.store(now_unix_ms() + RESHOW_SUPPRESSION_MS, Ordering::SeqCst);
}

pub fn tool_window_reshow_active() -> bool {
    now_unix_ms() < RESHOW_UNTIL_MS.load(Ordering::SeqCst)
}

/// 建一个永不显示的普通隐藏顶层窗口当默认属主，进程退出时由系统回收。
///
/// 按微软任务栏规则，可见窗口以隐藏窗口为属主就不会占任务栏按钮、不进 Alt+Tab，而且属主关系
/// 不会被界面库重写样式时抹掉。注意不能拿 message-only 窗口（如单实例监听窗口）当属主：
/// 它不是普通顶层窗口，设属主会静默失败、读回来还是 0。
pub fn install_default_owner() -> bool {
    unsafe {
        match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("IconDockOwner"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) {
            Ok(hwnd) if !hwnd.0.is_null() => {
                DEFAULT_OWNER.store(hwnd.0 as isize, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }
}

const STYLE_GUARD_PROP: windows::core::PCWSTR = w!("IconDockStyleGuard");
const STYLE_GUARD_SUBCLASS_ID: usize = 0x4943_4453;

/// 给窗口装上工具窗口样式守卫（重复安装直接返回成功）。
///
/// 界面库（winit）每次刷新显隐、焦点、激活等状态，都会按内部缓存整体重写扩展样式，把
/// `WS_EX_TOOLWINDOW` 抹掉、把 `WS_EX_APPWINDOW` 写回来，手工补写根本追不上（面板一切回来
/// 任务栏按钮就闪现）。这里挂 subclass 拦 `WM_STYLECHANGING`，在样式落盘前当场改对。
pub fn install_style_guard(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let h = HWND(hwnd as _);
        if !GetPropW(h, STYLE_GUARD_PROP).0.is_null() {
            return true;
        }
        let installed =
            SetWindowSubclass(h, Some(style_guard_proc), STYLE_GUARD_SUBCLASS_ID, 0).as_bool();
        if installed {
            // 存一个非空指针当"已安装"标记用，不解引用
            let _ = SetPropW(
                h,
                STYLE_GUARD_PROP,
                Some(HANDLE(std::ptr::without_provenance_mut(1))),
            );
        }
        installed
    }
}

unsafe extern "system" fn style_guard_proc(
    hwnd: HWND,
    umsg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uidsubclass: usize,
    _dwrefdata: usize,
) -> LRESULT {
    if umsg == WM_STYLECHANGING && wparam.0 == GWL_EXSTYLE.0 as usize {
        let styles = lparam.0 as *mut STYLESTRUCT;
        if !styles.is_null() {
            let new = ((*styles).styleNew & !WS_EX_APPWINDOW.0) | WS_EX_TOOLWINDOW.0;
            // 界面库每次想把 APPWINDOW 写回来时打一条日志，方便排查任务栏闪现
            if (*styles).styleNew & WS_EX_APPWINDOW.0 != 0 {
                eprintln!(
                    "[守卫] 0x{:X} 拦下重写 0x{:X}→0x{:X}",
                    hwnd.0 as usize,
                    (*styles).styleOld,
                    (*styles).styleNew
                );
            }
            (*styles).styleNew = new;
        }
        return LRESULT(0);
    }
    DefSubclassProc(hwnd, umsg, wparam, lparam)
}

static SEEN_WINDOWS: Mutex<Option<HashSet<isize>>> = Mutex::new(None);

/// 枚举本进程所有顶层窗口，补上属主与工具窗口样式，返回处理的窗口数。
/// 不靠句柄登记表，界面库后来新建的窗口也能覆盖到；跳过托盘回调窗口与默认属主窗口自身。
pub fn apply_tool_window_to_process_windows() -> usize {
    let mut ctx = EnumCtx {
        pid: unsafe { GetCurrentProcessId() },
        owner: DEFAULT_OWNER.load(Ordering::SeqCst),
        count: 0,
    };
    unsafe {
        let _ = EnumWindows(
            Some(visit_window_for_tool_window),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }
    ctx.count
}

struct EnumCtx {
    pid: u32,
    owner: isize,
    count: usize,
}

unsafe extern "system" fn visit_window_for_tool_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.pid && hwnd.0 as isize != ctx.owner {
        let mut buf = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..len]);
        if class != "SlintSystemTrayWindow" && set_tool_window(hwnd.0 as isize) {
            ctx.count += 1;
            if let Ok(mut seen) = SEEN_WINDOWS.lock() {
                if seen
                    .get_or_insert_with(HashSet::new)
                    .insert(hwnd.0 as isize)
                {
                    eprintln!("[窗口] 新实体 0x{:X} cls={}", hwnd.0 as usize, class);
                }
            }
        }
    }
    BOOL(1)
}

/// 把窗口设成工具窗口：不占任务栏按钮，也不进 Alt+Tab。三管齐下：
/// 1. 装样式守卫挡住 winit 对扩展样式的整体重写；
/// 2. 设隐藏顶层窗口当属主（双保险，属主关系不会被样式重写抹掉）；
/// 3. 必要时藏一下再不激活地显示回来：系统只在窗口隐藏时才重新评估任务栏按钮，
///    不这么走一趟，之前已经显示出来的任务栏按钮和 Alt+Tab 条目不会撤。
///
/// 窗口实体由界面库在事件循环里惰性创建，刚调 `show` 时句柄可能还是 0，这时返回 false。
pub fn set_tool_window(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    install_style_guard(hwnd);
    let owner = DEFAULT_OWNER.load(Ordering::SeqCst);
    unsafe {
        let h = HWND(hwnd as _);
        let had_owner = owner != 0 && GetWindowLongPtrW(h, GWLP_HWNDPARENT) == owner;
        // GWLP_HWNDPARENT 设置的是属主，不是父子窗口关系；窗口也不能拿自己当属主
        let setting_owner = owner != 0 && owner != hwnd && !had_owner;
        if setting_owner {
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, owner);
        }
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        // 句柄无效时样式读出来是 0；正常窗口至少带 WS_EX_WINDOWEDGE，不会是 0
        if style == 0 {
            return false;
        }
        let lost_tool = style & WS_EX_TOOLWINDOW.0 as isize == 0;
        let has_appwindow = style & WS_EX_APPWINDOW.0 as isize != 0;
        let updated = (style & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, updated);
        if IsWindowVisible(h).as_bool() && (setting_owner || lost_tool || has_appwindow) {
            arm_reshow_suppression();
            let _ = ShowWindow(h, SW_HIDE);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::sync::Mutex;

    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowLongPtrW, IsWindowVisible, SetWindowLongPtrW,
        GWLP_HWNDPARENT, GWL_EXSTYLE, WINDOW_EX_STYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    use super::{
        arm_reshow_suppression, ensure_restored, install_default_owner, install_style_guard,
        now_unix_ms, set_backdrop, set_foreground_window, set_tool_window, set_window_big_icon,
        tool_window_reshow_active, Backdrop, DEFAULT_OWNER, RESHOW_UNTIL_MS,
    };
    use icondock_core::platform::PlatformError;

    /// 会写全局抑制期与属主句柄的测试都要拿这把锁，防止并行测试互相踩
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn 窗口句柄无效时不设图标并返回失败() {
        assert!(!set_window_big_icon(0));
    }

    #[test]
    fn 窗口句柄无效时不改样式并返回失败() {
        assert!(!set_tool_window(0));
    }

    #[test]
    fn 窗口句柄无效时视作无需还原() {
        assert!(ensure_restored(0));
    }

    #[test]
    fn 窗口句柄无效时不设前台并返回失败() {
        assert!(!set_foreground_window(0));
    }

    /// 句柄检查必须排在系统版本检查之前：CI 的 Server 2022 低于 22621，顺序反了这里会报 Unsupported 而不是 System
    #[test]
    fn 窗口句柄无效时设背景返回错误() {
        let error = set_backdrop(0, Backdrop::Mica).expect_err("句柄为 0 应当返回错误");
        assert!(
            matches!(error, PlatformError::System(_)),
            "应当是 System 错误，实际是 {error:?}"
        );
    }

    #[test]
    fn 窗口句柄无效时不装守卫并返回失败() {
        assert!(!install_style_guard(0));
    }

    #[test]
    fn 藏显抑制期过截止时刻后失效() {
        let _guard = TEST_LOCK.lock().unwrap();
        RESHOW_UNTIL_MS.store(now_unix_ms() + 10_000, Ordering::SeqCst);
        assert!(tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(now_unix_ms().saturating_sub(1), Ordering::SeqCst);
        assert!(!tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
    }

    #[test]
    fn 记抑制期后立刻生效() {
        let _guard = TEST_LOCK.lock().unwrap();
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
        assert!(!tool_window_reshow_active());
        arm_reshow_suppression();
        assert!(tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
    }

    #[test]
    fn 可见窗口补工具窗口后样式属主就位且仍可见() {
        let _guard = TEST_LOCK.lock().unwrap();
        if DEFAULT_OWNER.load(Ordering::SeqCst) == 0 && !install_default_owner() {
            panic!("建属主窗口失败");
        }
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("IconDockToolWindowTest"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .expect("测试窗口创建失败");
            let id = hwnd.0 as isize;
            assert!(set_tool_window(id));
            let h = HWND(id as _);
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
            assert_ne!(style & WS_EX_TOOLWINDOW.0 as isize, 0, "工具窗口位要在");
            assert_eq!(style & WS_EX_APPWINDOW.0 as isize, 0, "APPWINDOW 位要清掉");
            assert_eq!(
                GetWindowLongPtrW(h, GWLP_HWNDPARENT),
                DEFAULT_OWNER.load(Ordering::SeqCst),
                "属主要设上"
            );
            assert!(IsWindowVisible(h).as_bool(), "藏显重估后窗口还在显示");
            assert!(
                tool_window_reshow_active(),
                "可见窗口被藏显重估过，抑制期要生效"
            );
            let _ = DestroyWindow(hwnd);
            RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
        }
    }

    #[test]
    fn 界面库重写样式后守卫当场纠正() {
        let _guard = TEST_LOCK.lock().unwrap();
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("IconDockStyleGuardTest"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .expect("测试窗口创建失败");
            let id = hwnd.0 as isize;
            assert!(super::install_style_guard(id), "守卫要装上");
            assert!(super::install_style_guard(id));
            let h = HWND(id as _);
            // 模拟 winit 按缓存整体重写扩展样式
            let rewritten = (GetWindowLongPtrW(h, GWL_EXSTYLE)
                & !(super::WS_EX_TOOLWINDOW.0 as isize))
                | super::WS_EX_APPWINDOW.0 as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, rewritten);
            let landed = GetWindowLongPtrW(h, GWL_EXSTYLE);
            assert_eq!(
                landed & super::WS_EX_APPWINDOW.0 as isize,
                0,
                "APPWINDOW 要被守卫拦下"
            );
            assert_ne!(
                landed & super::WS_EX_TOOLWINDOW.0 as isize,
                0,
                "TOOLWINDOW 要被守卫补回"
            );
            let _ = DestroyWindow(hwnd);
        }
    }
}
