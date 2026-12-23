//! 隐藏与显示桌面图标：写 `HideIcons` 注册表值并通知资源管理器刷新。
//!
//! 实现对应方案 4.10：写 `HKCU\...\Explorer\Advanced` 下的 `HideIcons`（DWORD），
//! 再广播 `WM_SETTINGCHANGE("ShellState")` 让资源管理器重读。

use windows::core::HSTRING;
use windows::Win32::System::Registry::{KEY_READ, KEY_SET_VALUE};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use crate::registry;
use icondock_core::platform::PlatformResult;

const ADVANCED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const HIDE_ICONS_VALUE: &str = "HideIcons";

/// 桌面图标现在是不是隐藏的。值不存在视为 0（显示）。
pub(crate) fn desktop_icons_hidden() -> PlatformResult<bool> {
    let hkey = registry::open_key(ADVANCED_KEY, KEY_READ)?;
    let value = registry::read_dword(hkey, HIDE_ICONS_VALUE);
    registry::close_key(hkey);
    Ok(value.unwrap_or(0) != 0)
}

/// 隐藏或显示桌面图标，然后通知资源管理器刷新。
pub(crate) fn set_desktop_icons_hidden(hidden: bool) -> PlatformResult<()> {
    let hkey = registry::create_key(ADVANCED_KEY, KEY_SET_VALUE)?;
    let result = registry::write_dword(hkey, HIDE_ICONS_VALUE, u32::from(hidden));
    registry::close_key(hkey);
    result?;
    notify_shell();
    Ok(())
}

/// 广播 `WM_SETTINGCHANGE("ShellState")`，资源管理器收到后重读 HideIcons。
fn notify_shell() {
    let param = HSTRING::from("ShellState");
    // 安全性：SendMessageTimeoutW 只读参数；广播可能慢，超时 1 秒并跳过挂起的窗口
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
    }
}
