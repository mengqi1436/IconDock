//! 全屏检测与前台进程名查询。核心判断放在纯函数 [`is_fullscreen`] 里方便测试。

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

use crate::util::{to_rect, utf16_buf_to_string};
use icondock_core::platform::Rect;

/// 前台窗口是不是全屏程序。查询失败按"不是全屏"处理。
pub(crate) fn foreground_is_fullscreen() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return false;
        }

        let mut class_buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class_buf);
        let class_name = utf16_buf_to_string(&class_buf[..n.max(0) as usize]);
        let is_shell = hwnd == GetShellWindow() || hwnd == GetDesktopWindow();

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let own_window = pid == GetCurrentProcessId();

        let mut raw = RECT::default();
        if GetWindowRect(hwnd, &mut raw).is_err() {
            return false;
        }
        let window_rect = to_rect(&raw);

        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            return false;
        }
        let monitor_rect = to_rect(&mi.rcMonitor);

        // 带标题栏或可调边框的窗口即使铺满屏幕也只是最大化，不是真全屏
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

/// 前台窗口是不是本进程的。右键菜单、对话框等本进程窗口抢走前台时也会触发面板失焦，
/// 界面层靠这个区分"用户点去了别处"和"只是弹了自己的窗口"，避免误隐藏面板。
pub(crate) fn foreground_is_ours() -> bool {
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

/// 前台窗口所属进程的可执行文件名（不含路径）。
pub(crate) fn foreground_process_name() -> Option<String> {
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
        let full = utf16_buf_to_string(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
    }
}

/// 全屏判定规则：排除桌面、任务栏和本进程窗口；窗口铺满所在显示器、且没有标题栏和可调边框才算全屏。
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
