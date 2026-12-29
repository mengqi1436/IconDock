//! Windows 平台层，所有 Win32 调用都收在这里。
//! 大部分功能走 [`RealPlatform`]；少数直接操作窗口句柄的函数单独导出，由界面层调用。

use std::sync::atomic::{AtomicBool, Ordering};

mod autostart;
mod com;
mod desktop_icons;
mod dialog;
mod fullscreen;
mod icon;
mod launch;
mod monitors;
mod power;
mod real;
mod registry;
mod scan;
mod single_instance;
mod sysinfo;
mod util;
mod window;

pub use real::RealPlatform;
pub use single_instance::{acquire_single_instance, ShowRequestListener, SingleInstanceGuard};
pub use window::{
    apply_tool_window_to_process_windows, ensure_restored, install_default_owner,
    install_style_guard, set_backdrop, set_foreground_window, set_tool_window, set_window_big_icon,
    show_error_box, tool_window_reshow_active, Backdrop,
};

static INIT_CALLED: AtomicBool = AtomicBool::new(false);

/// 启动时最先调用，声明按显示器感知 DPI，之后拿到的坐标才是物理像素。
/// 重复声明或被 manifest 固定时系统会拒绝，属正常情况不中止启动；但第一次失败要记日志，
/// 因为不生效的话 `GetDpiForMonitor` 只会返回系统 DPI，缩放系数就错了。
pub fn init() {
    let first = !INIT_CALLED.swap(true, Ordering::SeqCst);
    unsafe {
        if let Err(error) = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ) {
            if first {
                eprintln!("[初始化] 按显示器声明 DPI 失败（{error}），缩放系数将按系统 DPI 计算");
            }
        }
    }
}
