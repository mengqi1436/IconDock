//! 直接面向窗口的几个调用：取前台、系统背景、深色模式、启动失败的提示框。
//! 应用层在界面线程上调用。
//!
//! 窗口句柄用 `isize` 传，这样 `windows` crate 的类型不会进入应用层。

use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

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
