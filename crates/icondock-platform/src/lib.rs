//! IconDock 的 Windows 平台层。全部 Win32 调用都集中在这个 crate 里。
//!
//! 分两类：
//!
//! - [`RealPlatform`] 实现 `icondock_core::platform::Platform`，是核心逻辑和界面层使用
//!   系统功能的唯一通道，由各个功能模块分工实现。
//! - [`set_foreground_window`] 等几个函数直接面向窗口，要拿窗口句柄，不适合放进契约，
//!   由应用层在界面线程上调用。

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

/// `init()` 是否已在本进程调用过：重复调用的失败不算数，只有第一次声明失败才取证。
static INIT_CALLED: AtomicBool = AtomicBool::new(false);

/// 进程级的初始化，程序启动后要最先调用：声明按显示器感知 DPI，之后拿到的坐标才
/// 都是物理像素。失败不中止启动（被程序清单固定或已声明过时系统拒绝是预期内的），
/// 但第一次声明就失败时打一条取证日志：显示器缩放系数的语义依赖这条声明成功
/// （`GetDpiForMonitor` 对非 per-monitor 进程返回系统 DPI）。
pub fn init() {
    let first = !INIT_CALLED.swap(true, Ordering::SeqCst);
    // 安全性：SetProcessDpiAwarenessContext 只有标量参数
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
