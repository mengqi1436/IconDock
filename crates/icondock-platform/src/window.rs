//! 直接面向窗口的几个调用：取前台、系统背景、深色模式、启动失败的提示框。
//! 应用层在界面线程上调用。
//!
//! 窗口句柄用 `isize` 传，这样 `windows` crate 的类型不会进入应用层。

use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, LoadIconW, SendMessageW, SetForegroundWindow, ICON_BIG, WM_SETICON,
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

/// 把 exe 里编好的程序图标设成窗口的大图标，任务栏按钮与 Alt+Tab 用的是它。
/// 句柄无效或加载不到图标时返回 false。发出去之后不核对结果：那个系统调用返回的是被替换掉的
/// 旧图标，说明不了成败。
///
/// 标题栏用的小图标界面库会自己设，大图标它没设：Slint 1.19.1 创建窗口时只填了通用的
/// 那一档，没填 Windows 专属的任务栏图标（i-slint-backend-winit 的 winitwindowadapter.rs:723，
/// winit 的 platform_impl/windows/window.rs:1250-1251）。它只在窗口的图标属性运行期发生变化时
/// 才连大图标一起设（同文件 376-383），而窗口组件的这个属性是写死的，那条路径走不到。
/// 取 exe 里的图标而不是界面库里那张 32 像素的小图：它有 16 到 256 八档，缩到任务栏尺寸不走样。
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

#[cfg(test)]
mod tests {
    use super::set_window_big_icon;

    /// 窗口还没显示时取到的句柄是 0。这时不该去加载图标，也不能当成设成功了
    #[test]
    fn 窗口句柄无效时不设图标并返回失败() {
        assert!(!set_window_big_icon(0));
    }
}
