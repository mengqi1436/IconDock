//! 全屏检测与前台进程名。规则来自方案 7.4 的前两条（排除列表由界面层对照）。
//!
//! 判断核心拆成 [`is_fullscreen`] 纯函数，不碰 Win32，可以直接做单元测试。

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, GWL_STYLE, WS_CAPTION, WS_THICKFRAME,
};

use crate::util::utf16_buf_to_string;
use icondock_core::platform::Rect;

/// 前台窗口是不是全屏程序。查询失败按"不是全屏"处理。
pub(crate) fn foreground_is_fullscreen() -> bool {
    // 安全性：只读窗口信息，不修改任何状态
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return false;
        }

        // 类名：任务栏是 Shell_TrayWnd，桌面是 Progman / GetShellWindow / GetDesktopWindow
        let mut class_buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class_buf);
        let class_name = utf16_buf_to_string(&class_buf[..n.max(0) as usize]);
        let is_shell = hwnd == GetShellWindow() || hwnd == GetDesktopWindow();

        // 本进程自己的窗口（面板、热区）不算
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let own_window = pid == GetCurrentProcessId();

        // 窗口矩形；取不到按"不是全屏"处理
        let mut raw = RECT::default();
        if GetWindowRect(hwnd, &mut raw).is_err() {
            return false;
        }
        let window_rect = to_rect(&raw);

        // 所在显示器的矩形；取不到按"不是全屏"处理
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            return false;
        }
        let monitor_rect = to_rect(&mi.rcMonitor);

        // 样式：带标题栏或可调边框的，即使铺满屏幕也不是全屏（区分"无边框最大化"）
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;

        is_fullscreen(
            is_shell,
            &class_name,
            own_window,
            window_rect,
            Some(monitor_rect),
            style & WS_CAPTION.0 != 0,
            style & WS_THICKFRAME.0 != 0,
        )
    }
}

/// 当前前台窗口是不是本进程的。没有前台窗口或查询失败都按"不是"处理。
///
/// 面板自己的右键菜单、文件对话框、添加窗口都是本进程的窗口：它们抢走前台时面板会
/// 收到失焦事件，但用户并没有点去别处，界面层据此不隐藏面板（方案 7.2）。
pub(crate) fn foreground_is_ours() -> bool {
    // 安全性：只读窗口归属
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// 前台窗口所属进程的可执行文件名（不含路径）。取不到返回 `None`。
pub(crate) fn foreground_process_name() -> Option<String> {
    // 安全性：只读窗口与进程信息；进程句柄在出口 CloseHandle
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        if result.is_err() {
            return None;
        }
        // 只要文件名，不要完整路径
        let full = utf16_buf_to_string(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
    }
}

/// 方案 7.4 的前两条规则，纯函数，输入全是数据，方便单元测试：
///
/// 1. 桌面、任务栏、本进程自己的窗口不算全屏；
/// 2. 窗口矩形等于所在显示器矩形时，带标题栏或可调边框的不算全屏。
pub(crate) fn is_fullscreen(
    is_shell_or_desktop: bool,
    class_name: &str,
    own_window: bool,
    window: Rect,
    monitor: Option<Rect>,
    has_caption: bool,
    has_thickframe: bool,
) -> bool {
    if is_shell_or_desktop || own_window {
        return false;
    }
    if class_name == "Shell_TrayWnd" || class_name == "Progman" {
        return false;
    }
    let Some(monitor) = monitor else {
        return false;
    };
    let covers = window == monitor;
    if !covers {
        return false;
    }
    !(has_caption || has_thickframe)
}

/// RECT → 契约的 Rect。
fn to_rect(r: &RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

#[cfg(test)]
mod tests {
    use super::is_fullscreen;
    use icondock_core::platform::Rect;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    fn monitor() -> Rect {
        rect(0, 0, 1920, 1080)
    }

    /// 全屏游戏：无边框铺满显示器。
    const FULLSCREEN: (bool, bool) = (false, false);

    #[test]
    fn borderless_full_cover_window_is_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(is_fullscreen(
            false,
            "GameWindow",
            false,
            rect(0, 0, 1920, 1080),
            Some(monitor()),
            caption,
            thick
        ));
    }

    #[test]
    fn shell_desktop_window_is_not_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(!is_fullscreen(
            true,
            "Progman",
            false,
            rect(0, 0, 1920, 1080),
            Some(monitor()),
            caption,
            thick
        ));
    }

    #[test]
    fn taskbar_is_not_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(!is_fullscreen(
            false,
            "Shell_TrayWnd",
            false,
            rect(0, 1032, 1920, 48),
            Some(monitor()),
            caption,
            thick
        ));
    }

    #[test]
    fn own_window_is_not_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(!is_fullscreen(
            false,
            "IconDockPanel",
            true,
            rect(0, 0, 1920, 1080),
            Some(monitor()),
            caption,
            thick
        ));
    }

    #[test]
    fn partially_covering_window_is_not_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(!is_fullscreen(
            false,
            "GameWindow",
            false,
            rect(0, 0, 1919, 1080),
            Some(monitor()),
            caption,
            thick
        ));
    }

    #[test]
    fn full_cover_with_caption_or_thickframe_is_not_fullscreen() {
        // 无边框最大化窗口与真全屏矩形相同，靠样式区分（方案 7.4）
        assert!(!is_fullscreen(
            false,
            "Chrome_WidgetWin_1",
            false,
            rect(0, 0, 1920, 1080),
            Some(monitor()),
            true,
            false
        ));
        assert!(!is_fullscreen(
            false,
            "Chrome_WidgetWin_1",
            false,
            rect(0, 0, 1920, 1080),
            Some(monitor()),
            false,
            true
        ));
    }

    #[test]
    fn missing_monitor_rect_is_not_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        assert!(!is_fullscreen(
            false,
            "GameWindow",
            false,
            rect(0, 0, 1920, 1080),
            None,
            caption,
            thick
        ));
    }

    #[test]
    fn negative_origin_monitor_full_cover_is_fullscreen() {
        let (caption, thick) = FULLSCREEN;
        let second = rect(-1920, 0, 1920, 1080);
        assert!(is_fullscreen(
            false,
            "GameWindow",
            false,
            second,
            Some(second),
            caption,
            thick
        ));
    }
}
