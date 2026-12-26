//! 直接面向窗口的几个调用：取前台、系统背景、深色模式、启动失败的提示框。
//! 应用层在界面线程上调用。
//!
//! 窗口句柄用 `isize` 传，这样 `windows` crate 的类型不会进入应用层。

use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWINDOWATTRIBUTE,
};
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

/// 面板的系统背景材质，见方案第 5 节。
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
    // 安全性：模态显示一个系统对话框，直到用户点"确定"；不读写任何状态
    unsafe {
        MessageBoxW(
            None,
            &windows::core::HSTRING::from(message),
            &windows::core::HSTRING::from(title),
            MB_ICONERROR | MB_OK | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

/// 把窗口设为前台窗口，返回是否成功。
///
/// 面板 `show()` 之后必须调用，否则拿不到前台，键盘输入进不去，失焦事件也不会来
/// （方案 7.2）。从托盘或热区唤出时进程未必有前台权限，直接设置失败时轻点一下
/// Alt 解锁前台限制再重试一次——这是 g2 探针 `force_foreground` 验证过的做法。
/// 不用 `AttachThreadInput` 强抢前台，那会影响用户正在操作的窗口。
pub fn set_foreground_window(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    // 安全性：只读窗口状态；keybd_event 模拟一次 Alt 按键，30 毫秒后立即松开
    unsafe {
        let h = HWND(hwnd as _);
        if try_set_foreground(h) {
            return true;
        }
        // 轻点 ALT：系统会解除"别的进程拥有前台"的锁定，给我们放行
        // （VK_MENU 的虚拟键码是 18，keybd_event 的参数是 u8）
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

/// 直接尝试设前台并确认结果。
unsafe fn try_set_foreground(hwnd: HWND) -> bool {
    SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd
}

/// 设置系统背景材质。系统版本不支持时返回错误，调用方改用自绘的半透明底色。
pub fn set_backdrop(hwnd: isize, backdrop: Backdrop) -> PlatformResult<()> {
    // Mica / Acrylic 需要 Windows 11 22H2（内部版本 22621）及以上，见方案第 5 节
    if sysinfo::os_build_number() < 22621 {
        return Err(PlatformError::Unsupported(
            "系统背景需要 Windows 11 22H2（内部版本 22621）及以上".to_owned(),
        ));
    }
    if hwnd == 0 {
        return Err(PlatformError::System("窗口句柄无效".to_owned()));
    }
    // DWMSBT 值：1 无背景，2 Mica，3 Acrylic（g2 探针验证过）
    let value: u32 = match backdrop {
        Backdrop::None => 1,
        Backdrop::Mica => 2,
        Backdrop::Acrylic => 3,
    };
    // 安全性：DwmSetWindowAttribute 只读 value 的 4 个字节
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

/// 把 exe 里编好的程序图标设成窗口的大图标。返回是否设上了。
/// 发出去之后不核对结果：那个系统调用返回的是被替换掉的旧图标，说明不了成败。
///
/// 2026-12-24 起窗口都是工具窗口（见 [`set_tool_window`]），不占任务栏、不进 Alt+Tab，
/// 大图标眼下没有可见的去处。调用保留在面板一处：哪天面板要回任务栏或 Alt+Tab，
/// 把这里的调用加回来图标就绪；其余窗口的调用点已随窗口的工具窗口化一起撤销。
///
/// 界面库只会设小图标那一档：Slint 1.19.1 创建窗口时只填了通用的一档（
/// i-slint-backend-winit 的 winitwindowadapter.rs:723），只在图标属性运行期变化时才连
/// 大图标一起设（同文件 376-383），而窗口组件的这个属性是写死的，那条路径走不到。
/// 取 exe 里的图标而不是界面库里那张 32 像素的小图：它有 16 到 256 八档。
/// 窗口要先显示再调用，显示之前窗口实体还不存在。
pub fn set_window_big_icon(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    // 安全性：从本程序的资源里加载一个共享图标，只读；发的消息只改这一个窗口的图标
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return false;
        };
        // 图标资源的编号是 1，见 crates/icondock-app/resources/IconDock.rc
        let Ok(icon) = LoadIconW(
            Some(instance.into()),
            windows::core::PCWSTR(std::ptr::without_provenance(1)),
        ) else {
            return false;
        };
        if icon.0.is_null() {
            return false;
        }
        // 共享图标由系统管理，不用销毁
        SendMessageW(
            HWND(hwnd as _),
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icon.0 as isize)),
        );
    }
    true
}

/// 告诉系统这个窗口用深色还是浅色的边框与标题。
///
/// `DWMWA_USE_IMMERSIVE_DARK_MODE` 的属性值在新系统上是 20，旧系统的内部预览版
/// 是 19；20 失败时换 19 再试一次，仍然失败就忽略（不影响功能）。
pub fn set_dark_mode(hwnd: isize, dark: bool) {
    if hwnd == 0 {
        return;
    }
    let value: u32 = u32::from(dark);
    // 安全性：DwmSetWindowAttribute 只读 value 的 4 个字节
    unsafe {
        if DwmSetWindowAttribute(
            HWND(hwnd as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const u32 as *const core::ffi::c_void,
            4,
        )
        .is_err()
        {
            let _ = DwmSetWindowAttribute(
                HWND(hwnd as _),
                DWMWINDOWATTRIBUTE(19),
                &value as *const u32 as *const core::ffi::c_void,
                4,
            );
        }
    }
}

/// 窗口处于最小化状态时把它还原成正常大小，返回还原后窗口是否正常（不最小化）。
///
/// 面板被 Win+Down 之类最小化后，普通显示只会让它以一条最小化的小条躺在屏幕上。
/// 句柄无效或窗口本来就正常时返回 true（调用方不需要区分"没最小化"与"没还原成"）。
pub fn ensure_restored(hwnd: isize) -> bool {
    if hwnd == 0 {
        return true;
    }
    // 安全性：只读一个窗口状态、还原这一个窗口
    unsafe {
        let h = HWND(hwnd as _);
        if IsIconic(h).as_bool() {
            // 返回值是"窗口是否还是最小化"，紧接着的 IsIconic 就是核对，不需要它
            let _ = ShowWindow(h, SW_RESTORE);
        }
        !IsIconic(h).as_bool()
    }
}

/// 默认属主：本程序自建的那个永不显示的顶层窗口的句柄，[`set_tool_window`] 把它设为
/// 每个窗口的属主。
static DEFAULT_OWNER: AtomicIsize = AtomicIsize::new(0);

/// 藏显重估抑制期的截止时刻（unix 毫秒）。藏显那一拍界面库会异步收到 `Focused(false)`，
/// 应用层用 [`tool_window_reshow_active`] 把它和"用户点到了别处"区分开，防止面板刚唤出
/// 就因为这一下失焦被自动藏掉。
static RESHOW_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

/// 抑制期长度：从藏显到失焦事件派发的富余时间
const RESHOW_SUPPRESSION_MS: u64 = 200;

/// 现在的 unix 毫秒。系统时钟倒退等拿不到时按 0 算，抑制期最多少生效一次
fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 记下抑制期：接下来 [`RESHOW_SUPPRESSION_MS`] 毫秒内的失焦事件是藏显自己造成的
fn arm_reshow_suppression() {
    RESHOW_UNTIL_MS.store(now_unix_ms() + RESHOW_SUPPRESSION_MS, Ordering::SeqCst);
}

/// 藏显重估造成的失焦抑制期是否还在生效。应用层在窗口事件回调里先问这一句，
/// 再决定要不要把失焦当成"用户点到了别处"。
pub fn tool_window_reshow_active() -> bool {
    now_unix_ms() < RESHOW_UNTIL_MS.load(Ordering::SeqCst)
}

/// 建一个永不显示的顶层窗口作为默认属主。返回是否建成了。
///
/// 微软任务栏文档：可见窗口以隐藏窗口为属主时不占任务栏按钮、也不进 Alt+Tab。
/// 属主关系不属于会被界面库重写的扩展样式，设一次永久有效。不能用单实例监听那个
/// message-only 窗口当属主：message-only 不是普通顶层窗口，设属主会静默失败（实测
/// 本机属主读回 0）；这里自己建一个无 WS_VISIBLE、0 尺寸的隐藏顶层窗口。进程退出时
/// 由系统回收，不主动销毁。
pub fn install_default_owner() -> bool {
    // 安全性：建一个隐藏顶层窗口，无消息处理需求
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

/// 样式守卫的窗口属性名与 subclass 编号：装没装过的标记
const STYLE_GUARD_PROP: windows::core::PCWSTR = w!("IconDockStyleGuard");
const STYLE_GUARD_SUBCLASS_ID: usize = 0x4943_4453;

/// 给窗口装上工具窗口样式守卫，返回是否就位。装过是幂等的成功。
///
/// 界面库（winit）的窗口状态是缓存驱动的：显隐、焦点、激活、最小化等每一次状态刷新
/// 都会按缓存整体重写扩展样式（`SetWindowLongW(GWL_EXSTYLE, …)`），把 `WS_EX_APPWINDOW`
/// 带回来、把 `WS_EX_TOOLWINDOW` 抹掉。手工补写永远追不上重写，面板一被激活（比如
/// Alt+Tab 切过来）按钮就闪现。守卫按官方 `WM_STYLECHANGING` 机制挂 subclass：凡是
/// 即将落盘的扩展样式一律当场纠正，Shell 从任何时点评估看到的都是工具窗口语义。
pub fn install_style_guard(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    // 安全性：SetWindowSubclass 只挂本进程窗口的回调；属性只存一个非零标记
    unsafe {
        let h = HWND(hwnd as _);
        if !GetPropW(h, STYLE_GUARD_PROP).0.is_null() {
            return true;
        }
        let installed =
            SetWindowSubclass(h, Some(style_guard_proc), STYLE_GUARD_SUBCLASS_ID, 0).as_bool();
        if installed {
            // 非零指针当标记用，从不解引用；without_provenance_mut 是 clippy 认可的写法
            let _ = SetPropW(
                h,
                STYLE_GUARD_PROP,
                Some(HANDLE(std::ptr::without_provenance_mut(1))),
            );
        }
        installed
    }
}

/// 守卫回调：扩展样式即将改变时清掉 APPWINDOW、补上 TOOLWINDOW，其余消息照旧下发
///
/// 安全性：lParam 按 WM_STYLECHANGING 文档指向 STYLESTRUCT，只改 styleNew 的两个位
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
            // 取证：界面库重写把 APPWINDOW 带回来的每一拍都留痕（调试版控制台可见）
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

/// 兜底枚举见过的窗口句柄：新出现的实体取证打点（调试版控制台可见）
static SEEN_WINDOWS: Mutex<Option<HashSet<isize>>> = Mutex::new(None);

/// 对本进程所有顶层窗口补上属主与工具窗口样式。返回处理了几个窗口。
///
/// 启动后的第一拍与每秒兜底用它，不依赖任何句柄登记表：界面库新建的窗口也一并覆盖。
/// 托盘窗口（界面库的 SystemTrayIcon 回调窗口）与属主窗口自身跳过。
pub fn apply_tool_window_to_process_windows() -> usize {
    let mut ctx = EnumCtx {
        pid: unsafe { GetCurrentProcessId() },
        owner: DEFAULT_OWNER.load(Ordering::SeqCst),
        count: 0,
    };
    // 安全性：回调只读窗口归属与类名，只对属于本进程的窗口改样式与属主
    unsafe {
        let _ = EnumWindows(
            Some(visit_window_for_tool_window),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }
    ctx.count
}

/// 枚举回调的上下文：目标进程号、属主窗口句柄、已处理的窗口数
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
            // 新出现的实体打点：热区 rebuild 之类销毁重建的窗口从这里现形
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

/// 把窗口设成工具窗口：不在任务栏占按钮，也不进 Alt+Tab。返回是否设上了。
///
/// 2026-12-24 拍板：程序的常驻标志是托盘图标，四个窗口（面板、顶边热区、添加、属性）
/// 都不占任务栏按钮。界面库没有"跳过任务栏"的属性，做法按微软任务栏文档的几条并用：
/// 1. 样式守卫（根修）：[`install_style_guard`] 按 `WM_STYLECHANGING` 挡住界面库的
///    样式重写，落盘的扩展样式永远是工具窗口语义，Shell 在显隐、激活、Alt+Tab 等
///    任何时点评估都不会安排按钮；
/// 2. 属主：把 [`install_default_owner`] 建好的隐藏窗口设为本窗口的属主，重写抹不掉
///    的属主关系，双保险；
/// 3. 藏显重估（兜底）：Shell 只在窗口隐藏时才重新评估按钮，守卫装上之前窗口已经
///    可见过的（比如守卫装好的同一拍里面板正显示着），要藏一下再不激活地显示回来，
///    已经发出去的按钮与 Alt+Tab 条目才会撤掉（见函数末尾）。
///
/// 时机：窗口实体是界面库在事件循环回调里惰性创建的，登记显示（show）时实体还不存在，
/// 此时取到的句柄是 0，这里直接返回 false。之后每次显示后调用都按需重估，已就位时
/// 是幂等的空操作。
pub fn set_tool_window(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    // 守卫先装上：这之后的样式写入与界面库的重写都逃不出纠正
    install_style_guard(hwnd);
    let owner = DEFAULT_OWNER.load(Ordering::SeqCst);
    // 安全性：读写这一个窗口的扩展样式与属主，必要时隐藏再显示一次
    unsafe {
        let h = HWND(hwnd as _);
        let had_owner = owner != 0 && GetWindowLongPtrW(h, GWLP_HWNDPARENT) == owner;
        // GWLP_HWNDPARENT 设的是属主而不是父子关系；不能把窗口设成自己的属主
        let setting_owner = owner != 0 && owner != hwnd && !had_owner;
        if setting_owner {
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, owner);
        }
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        // 句柄无效时读样式得 0。本程序的窗口扩展样式至少含 WS_EX_WINDOWEDGE，
        // 不会恰好为 0
        if style == 0 {
            return false;
        }
        // 被界面库抹过的样式：缺工具窗口位或带回了 APPWINDOW，都要靠重估救回来
        let lost_tool = style & WS_EX_TOOLWINDOW.0 as isize == 0;
        let has_appwindow = style & WS_EX_APPWINDOW.0 as isize != 0;
        let updated = (style & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        // 写回结果不核对，与 set_window_big_icon 同理
        SetWindowLongPtrW(h, GWL_EXSTYLE, updated);
        // Shell 只在窗口隐藏时重新评估按钮：可见窗口这拍补了属主或样式，藏一下再
        // 不激活地显示回来，Shell 才会撤掉已经发出去的任务栏按钮与 Alt+Tab 条目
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
        arm_reshow_suppression, ensure_restored, install_default_owner, now_unix_ms,
        set_tool_window, set_window_big_icon, tool_window_reshow_active, DEFAULT_OWNER,
        RESHOW_UNTIL_MS,
    };

    /// 会写全局抑制期与属主句柄的测试都要拿这把锁，防止并行测试互相踩
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    /// 窗口还没显示时取到的句柄是 0。这时不该去加载图标，也不能当成设成功了
    #[test]
    fn 窗口句柄无效时不设图标并返回失败() {
        assert!(!set_window_big_icon(0));
    }

    /// 同上：句柄无效时不改样式，也不能当成设成功了
    #[test]
    fn 窗口句柄无效时不改样式并返回失败() {
        assert!(!set_tool_window(0));
    }

    /// 句柄无效时视作"不需要还原"，调用方接着做自己的事
    #[test]
    fn 窗口句柄无效时视作无需还原() {
        assert!(ensure_restored(0));
    }

    /// 抑制期只在截止时刻前生效：置一个未来时刻算生效，过点或清零都算失效
    #[test]
    fn 藏显抑制期过截止时刻后失效() {
        let _guard = TEST_LOCK.lock().unwrap();
        RESHOW_UNTIL_MS.store(now_unix_ms() + 10_000, Ordering::SeqCst);
        assert!(tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(now_unix_ms().saturating_sub(1), Ordering::SeqCst);
        assert!(!tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
    }

    /// 记抑制期会把截止时刻推到 200 毫秒后，随后回落到失效
    #[test]
    fn 记抑制期后立刻生效() {
        let _guard = TEST_LOCK.lock().unwrap();
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
        assert!(!tool_window_reshow_active());
        arm_reshow_suppression();
        assert!(tool_window_reshow_active());
        RESHOW_UNTIL_MS.store(0, Ordering::SeqCst);
    }

    /// 可见窗口补完工具窗口后：样式就位、属主就位、窗口还在显示，抑制期已生效
    #[test]
    fn 可见窗口补工具窗口后样式属主就位且仍可见() {
        let _guard = TEST_LOCK.lock().unwrap();
        if DEFAULT_OWNER.load(Ordering::SeqCst) == 0 && !install_default_owner() {
            panic!("建属主窗口失败");
        }
        // 安全性：测试自建自销一个顶层窗口，不碰别的窗口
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

    /// 模拟界面库的整体重写：直接写 APPWINDOW、抹掉 TOOLWINDOW，落盘值要被守卫当场纠正
    #[test]
    fn 界面库重写样式后守卫当场纠正() {
        let _guard = TEST_LOCK.lock().unwrap();
        // 安全性：测试自建自销一个顶层窗口，不碰别的窗口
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
            // 重复装是幂等成功
            assert!(super::install_style_guard(id));
            let h = HWND(id as _);
            // 界面库重写就是这个动作：按缓存整体覆盖扩展样式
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
