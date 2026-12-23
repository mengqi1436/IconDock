//! IconDock 的 Windows 平台层。全部 Win32 调用都集中在这个 crate 里。
//!
//! 分两类：
//!
//! - [`RealPlatform`] 实现 `icondock_core::platform::Platform`，是核心逻辑和界面层使用
//!   系统功能的唯一通道，由各个功能模块分工实现。
//! - [`set_foreground_window`] 等几个函数直接面向窗口，要拿窗口句柄，不适合放进契约，
//!   由应用层在界面线程上调用。
//!
//! M0 骨架阶段所有实现都返回"未实现"，由 M2 填充。

pub mod autostart;
pub mod desktop_icons;
pub mod fullscreen;
pub mod icon;
pub mod launch;
pub mod power;
pub mod real;
pub mod scan;
mod single_instance;
mod window;

pub use real::RealPlatform;
pub use single_instance::{acquire_single_instance, ShowRequestListener, SingleInstanceGuard};
pub use window::{set_backdrop, set_dark_mode, set_foreground_window, Backdrop};

/// 进程级的初始化，程序启动后要最先调用：声明按显示器感知 DPI，之后拿到的坐标才都是物理像素。
///
/// M0 骨架阶段是空操作，由 M2 实现。
pub fn init() {}
