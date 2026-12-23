//! 托盘：左键单击打开面板（方案 4.9）。
//! 右键菜单与气泡通知（热键占用、更新进度、上次异常退出）由后续里程碑实现。

// DockTray::new() 与 on_tray_clicked 都是生成代码的固有方法，不需要 ComponentHandle
use crate::DockTray;

/// 创建托盘图标并接好左键回调。有托盘图标在，`run_event_loop` 就不会因为
/// 面板隐藏而退出（Slint 1.19.1 实测行为），程序得以常驻。
pub fn create(on_clicked: impl Fn() + 'static) -> Result<DockTray, slint::PlatformError> {
    let tray = DockTray::new()?;
    tray.on_tray_clicked(on_clicked);
    Ok(tray)
}
