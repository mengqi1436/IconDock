//! 面板窗口的显示与隐藏（方案 4.1 的"关闭"行与多显示器行为）。
//!
//! 两条实测结论在这里落地：
//! 1. `show()` 之后必须显式调用 `set_foreground_window`，否则键盘进不去、失焦事件也不来；
//! 2. 失焦隐藏只针对面板窗口自己，热区窗口的焦点变化不参与。

use std::rc::Rc;

use slint::{ComponentHandle, PhysicalPosition, PhysicalSize};

use icondock_core::platform::{Platform, Point};

use crate::app::ShowSource;
use crate::geometry::{
    clamp_logical_size, effective_scale, monitor_for_point, placement, remember, GeometryStore,
    LogicalSize, DEFAULT_LOGICAL_SIZE,
};
use crate::App;

/// "自有弹出物计数"：面板因自己的弹出菜单、文件对话框而失焦时计数大于零，
/// 就忽略这次失焦不隐藏（方案 7.2）。M3 只放空接口，右键菜单里程碑会增减它。
#[derive(Debug, Default)]
pub struct PopupCounter {
    open_count: std::cell::Cell<u32>,
}

impl PopupCounter {
    /// 弹出物打开时加一。返回 `Rc` 包装方便在多个回调间共享。
    pub fn shared() -> Rc<Self> {
        Rc::new(Self::default())
    }

    #[allow(dead_code)] // 空接口：右键菜单里程碑接入
    pub fn push(&self) {
        self.open_count.set(self.open_count.get().saturating_add(1));
    }

    #[allow(dead_code)] // 空接口：右键菜单里程碑接入
    pub fn pop(&self) {
        self.open_count.set(self.open_count.get().saturating_sub(1));
    }

    pub fn has_popup_open(&self) -> bool {
        self.open_count.get() > 0
    }
}

/// 全屏暂停判定（方案 7.4 第 3 步）：前台是全屏程序、且它的进程不在用户排除列表里
/// 才暂停。进程名取不到时按"不在排除列表"处理，保守暂停。`excluded` 现在为空，
/// 后续里程碑从设置读取。
pub fn should_pause_for_fullscreen(
    fullscreen: bool,
    foreground_process: Option<&str>,
    excluded: &[String],
) -> bool {
    if !fullscreen {
        return false;
    }
    match foreground_process {
        Some(name) => !excluded
            .iter()
            .any(|entry| entry.eq_ignore_ascii_case(name)),
        None => true,
    }
}

/// 显示面板。`source` 只用于日志。
pub fn show(app: &App, platform: &dyn Platform, store: &impl GeometryStore, source: ShowSource) {
    let monitors = match platform.monitors() {
        Ok(monitors) => monitors,
        Err(error) => {
            eprintln!("[面板] 唤出失败：拿不到显示器列表：{error}");
            return;
        }
    };
    let Some(monitor) = monitor_for_point(&monitors, platform.cursor_position()) else {
        eprintln!("[面板] 唤出失败：没有可用显示器");
        return;
    };

    let remembered = store.load();
    let logical = remembered
        .as_ref()
        .map(|geometry| LogicalSize::new(geometry.width, geometry.height))
        .unwrap_or(DEFAULT_LOGICAL_SIZE);
    let logical = clamp_logical_size(logical);
    let position = placement(monitor, remembered.as_ref(), logical);

    // 窗口尺寸用物理像素下发：跨屏缩放时 Slint 的逻辑像素按主屏折算，直接给物理值最稳
    let scale = effective_scale(monitor.scale_factor);
    let phys_w = (logical.width * scale).round().max(1.0) as u32;
    let phys_h = (logical.height * scale).round().max(1.0) as u32;

    let window = app.window();
    window.set_position(PhysicalPosition::new(position.x, position.y));
    window.set_size(PhysicalSize::new(phys_w, phys_h));
    if let Err(error) = app.show() {
        eprintln!("[面板] 显示失败：{error}");
        return;
    }
    // 显示后立刻把键盘焦点收进 Esc 处理域，再向系统要前台
    app.invoke_focus_input();

    let hwnd = hwnd_of(window);
    let foreground_ok = icondock_platform::set_foreground_window(hwnd);
    if platform.os_build_number() >= 22621 {
        // 系统背景材质。失败（太旧或调用不可用）就忽略：面板自带半透明底色兜底
        let _ = icondock_platform::set_backdrop(hwnd, icondock_platform::Backdrop::Mica);
    }
    eprintln!(
        "[面板] 唤出（{}）→ 显示器 ({},{}) {}x{} 缩放 {:.2}，位置 ({},{}) 尺寸 {}x{}，取前台 {}",
        source.name(),
        monitor.bounds.x,
        monitor.bounds.y,
        monitor.bounds.width,
        monitor.bounds.height,
        monitor.scale_factor,
        position.x,
        position.y,
        phys_w,
        phys_h,
        if foreground_ok { "成功" } else { "失败" },
    );
}

/// 隐藏面板，并把隐藏前的位置尺寸写进记忆。`reason` 只用于日志。
pub fn hide(app: &App, platform: &dyn Platform, store: &impl GeometryStore, reason: &str) {
    let window = app.window();
    if !window.is_visible() {
        return;
    }

    // 记住这次的位置尺寸：锚定面板中心所在的显示器
    let position = window.position();
    let size = window.size();
    let scale = f64::from(window.scale_factor());
    if let Ok(monitors) = platform.monitors() {
        let center = Point {
            x: position.x + size.width as i32 / 2,
            y: position.y + size.height as i32 / 2,
        };
        if let Some(monitor) = monitor_for_point(&monitors, Some(center)) {
            store.save(&remember(
                monitor,
                Point {
                    x: position.x,
                    y: position.y,
                },
                (size.width as i32, size.height as i32),
                scale,
            ));
        }
    }

    let _ = window.hide();
    eprintln!("[面板] 隐藏（{reason}）");
}

/// 从 Slint 窗口取 Win32 句柄。窗口是惰性创建的，`show()` 之前取到的是 0。
fn hwnd_of(window: &slint::Window) -> isize {
    use raw_window_handle::HasWindowHandle as _;
    window
        .window_handle()
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
            // raw-window-handle 0.6 里 hwnd.get() 已经是 isize
            raw_window_handle::RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::platform::Monitor;

    #[test]
    fn fullscreen_without_exclusions_pauses() {
        assert!(should_pause_for_fullscreen(true, Some("game.exe"), &[]));
    }

    #[test]
    fn no_fullscreen_never_pauses() {
        assert!(!should_pause_for_fullscreen(false, Some("game.exe"), &[]));
        assert!(!should_pause_for_fullscreen(false, None, &[]));
    }

    #[test]
    fn excluded_process_does_not_pause_despite_fullscreen() {
        let excluded = ["player.exe".to_owned()];
        assert!(!should_pause_for_fullscreen(
            true,
            Some("player.exe"),
            &excluded
        ));
        assert!(should_pause_for_fullscreen(
            true,
            Some("game.exe"),
            &excluded
        ));
        // 不区分大小写
        assert!(!should_pause_for_fullscreen(
            true,
            Some("PLAYER.EXE"),
            &excluded
        ));
    }

    #[test]
    fn unknown_foreground_process_conservatively_pauses() {
        assert!(should_pause_for_fullscreen(true, None, &[]));
    }

    #[test]
    fn popup_counter_blocks_focus_loss_when_open() {
        let counter = PopupCounter::shared();
        assert!(!counter.has_popup_open());
        counter.push();
        counter.push();
        assert!(counter.has_popup_open());
        counter.pop();
        assert!(counter.has_popup_open());
        counter.pop();
        counter.pop(); // 多减不会下溢
        assert!(!counter.has_popup_open());
    }

    #[test]
    fn monitor_helpers_accept_the_shared_types() {
        // 编译层面的护栏：panel 的公共函数与 geometry 的纯函数用同一套显示器类型
        fn takes_monitor(monitors: &[Monitor], point: Option<Point>) -> bool {
            monitor_for_point(monitors, point).is_some()
        }
        let monitors = [Monitor {
            bounds: icondock_core::platform::Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            },
            scale_factor: 1.0,
            is_primary: true,
        }];
        assert!(takes_monitor(&monitors, Some(Point { x: 1, y: 1 })));
    }
}
