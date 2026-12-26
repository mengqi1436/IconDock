//! IconDock 的 Windows 平台层。全部 Win32 调用都集中在这个 crate 里。
//!
//! 分两类：
//!
//! - [`RealPlatform`] 实现 `icondock_core::platform::Platform`，是核心逻辑和界面层使用
//!   系统功能的唯一通道，由各个功能模块分工实现。
//! - [`set_foreground_window`] 等几个函数直接面向窗口，要拿窗口句柄，不适合放进契约，
//!   由应用层在界面线程上调用。

pub mod autostart;
mod com;
pub mod desktop_icons;
mod dialog;
pub mod fullscreen;
pub mod icon;
pub mod launch;
pub mod monitors;
pub mod power;
mod real;
mod registry;
pub mod scan;
mod single_instance;
pub mod sysinfo;
mod util;
mod window;

pub use real::RealPlatform;
pub use single_instance::{acquire_single_instance, ShowRequestListener, SingleInstanceGuard};
pub use window::{
    apply_tool_window_to_process_windows, ensure_restored, install_default_owner,
    install_style_guard, set_backdrop, set_dark_mode, set_foreground_window, set_tool_window,
    set_window_big_icon, show_error_box, tool_window_reshow_active, Backdrop,
};

/// 进程级的初始化，程序启动后要最先调用：声明按显示器感知 DPI，之后拿到的坐标才
/// 都是物理像素。重复调用或被程序清单固定时失败，直接忽略。
pub fn init() {
    // 安全性：SetProcessDpiAwarenessContext 只有标量参数
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
}
