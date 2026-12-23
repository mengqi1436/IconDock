//! 托盘：左键单击打开面板，右键菜单里放"退出"（方案 4.9）。
//! 菜单里其余条目与气泡通知（热键占用、更新进度、上次异常退出）由后续里程碑实现。

// DockTray::new()、on_tray_clicked、on_quit_requested 都是生成代码的固有方法，不需要 ComponentHandle
use crate::DockTray;

/// 创建托盘图标并接好回调。有托盘图标在，`run_event_loop` 就不会因为
/// 面板隐藏而退出（Slint 1.19.1 实测行为），程序得以常驻。
///
/// `on_quit` 在用户点右键菜单的"退出 IconDock"时调用，应当让事件循环结束。
pub fn create(
    on_clicked: impl Fn() + 'static,
    on_quit: impl Fn() + 'static,
) -> Result<DockTray, slint::PlatformError> {
    let tray = DockTray::new()?;
    tray.on_tray_clicked(on_clicked);
    tray.on_quit_requested(on_quit);
    Ok(tray)
}
