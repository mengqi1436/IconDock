//! 直接面向窗口的几个调用：取前台、系统背景、深色模式。应用层在界面线程上调用。
//!
//! 窗口句柄用 `isize` 传，这样 `windows` crate 的类型不会进入应用层。
//! M0 骨架阶段都是空操作，由 M2 填充。

use icondock_core::platform::{PlatformError, PlatformResult};

/// 面板的系统背景材质，见方案第 5 节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backdrop {
    None,
    Mica,
    Acrylic,
}

/// 把窗口设为前台窗口，返回是否成功。
///
/// 面板 `show()` 之后必须调用，否则拿不到前台，键盘输入进不去，失焦事件也不会来。
/// 从托盘或热区唤出时进程未必有前台权限，实现要带兜底。
pub fn set_foreground_window(_hwnd: isize) -> bool {
    false
}

/// 设置系统背景材质。系统版本不支持时返回错误，调用方改用自绘的半透明底色。
pub fn set_backdrop(_hwnd: isize, _backdrop: Backdrop) -> PlatformResult<()> {
    Err(PlatformError::Unsupported("尚未实现：系统背景".to_owned()))
}

/// 告诉系统这个窗口用深色还是浅色的边框与标题。
pub fn set_dark_mode(_hwnd: isize, _dark: bool) {}
