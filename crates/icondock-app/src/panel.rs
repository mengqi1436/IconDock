//! 面板窗口的显示与隐藏。
//!
//! `show()` 之后必须再调 `set_foreground_window`，否则 Windows 不把键盘焦点交过来，失焦事件也不来。

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use slint::{ComponentHandle, PhysicalPosition, PhysicalSize};

use icondock_core::platform::{Platform, Point};

use crate::app::ShowSource;
use crate::geometry::{
    clamp_logical_size, effective_scale, monitor_for_point, physical_pixels, placement, remember,
    GeometryStore, LogicalSize, DEFAULT_LOGICAL_SIZE,
};
use crate::App;

/// 面板是否可见。后台更新线程也读它判断能否安装更新，而 Slint 窗口状态只能在主线程碰，所以用原子量。
static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);

/// 面板是否显示着，任何线程都能调。
pub fn panel_visible() -> bool {
    PANEL_VISIBLE.load(Ordering::SeqCst)
}

/// 自有弹窗（文件对话框、添加/属性窗口）的打开计数：大于 0 时面板失焦也不隐藏。push 和 pop 必须成对。
///
/// 右键菜单不走这里：它没有可靠的关闭回调，计进去就会漏减。菜单开着时前台是本进程菜单窗口，
/// 由 [`should_hide_on_focus_loss`] 的前台判断放行。
#[derive(Debug, Default)]
pub struct PopupCounter {
    open_count: std::cell::Cell<u32>,
}

impl PopupCounter {
    pub fn shared() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn push(&self) {
        self.open_count.set(self.open_count.get().saturating_add(1));
    }

    pub fn pop(&self) {
        self.open_count.set(self.open_count.get().saturating_sub(1));
    }

    /// 全部清零，在面板下次显示时兜底修掉漏掉的 pop。
    pub fn reset(&self) {
        self.open_count.set(0);
    }

    pub fn has_popup_open(&self) -> bool {
        self.open_count.get() > 0
    }
}

/// 面板失焦时是否隐藏。三种情况不算用户点去别处，不隐藏：
///
/// - 自己的弹窗开着；
/// - 前台仍是本进程（如右键菜单弹着；点去别的程序时前台一定属于别的进程）；
/// - 正在录制热键：按 Win 这类系统键会弹出开始菜单抢走焦点，不能因此打断录制。
pub fn should_hide_on_focus_loss(
    popups_open: bool,
    foreground_is_ours: bool,
    hotkey_recording: bool,
) -> bool {
    !popups_open && !foreground_is_ours && !hotkey_recording
}

/// 前台是全屏程序、且进程名不在排除列表里才暂停。进程名取不到时保守按暂停处理。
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

/// 一次唤出请求要做的动作：只有热键会触发 Hide（当开关用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelAction {
    Show,
    Hide,
}

/// 面板隐藏时一律 Show；已显示时只有热键是 Hide（用户拿它当开关），托盘、热区等其它来源仍只是再显示一次。
pub fn action_for(source: ShowSource, visible: bool) -> PanelAction {
    if visible && source == ShowSource::Hotkey {
        PanelAction::Hide
    } else {
        PanelAction::Show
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

    // 尺寸直接下发物理像素：Slint 逻辑像素跨屏时按主屏缩放折算，容易算错
    let scale = effective_scale(monitor.scale_factor);
    let phys_w = physical_pixels(logical.width, scale).max(1.0) as u32;
    let phys_h = physical_pixels(logical.height, scale).max(1.0) as u32;

    let window = app.window();
    window.set_position(PhysicalPosition::new(position.x, position.y));
    window.set_size(PhysicalSize::new(phys_w, phys_h));
    // 显示前先落位属主和工具窗口样式，让任务栏从第一帧就看不到按钮；实体没建时句柄为 0，空跑一次无害
    let _ = icondock_platform::set_tool_window(hwnd_of(window));
    if let Err(error) = app.show() {
        eprintln!("[面板] 显示失败：{error}");
        return;
    }
    PANEL_VISIBLE.store(true, Ordering::SeqCst);
    // 先把键盘焦点收进面板的 Esc 处理域，再向系统要前台
    app.invoke_focus_input();

    let hwnd = hwnd_of(window);
    // 最小化过的窗口要调还原，普通 show 只会留一条最小化的小条在屏幕上
    let _ = icondock_platform::ensure_restored(hwnd);
    // 再补一次工具窗口样式和大图标：实体若是在上面 show 时才建好的，前面那次句柄为 0 没设上
    let tool_ok = icondock_platform::set_tool_window(hwnd);
    let icon_ok = icondock_platform::set_window_big_icon(hwnd);
    let foreground_ok = icondock_platform::set_foreground_window(hwnd);
    if platform.os_build_number() >= 22621 {
        // Mica 背景只有新版系统支持，失败就忽略，面板自带半透明底色兜底
        let _ = icondock_platform::set_backdrop(hwnd, icondock_platform::Backdrop::Mica);
    }
    crate::app::panel_ui::panel_shown();
    // 兜底复位热键录制标志：设置弹窗若被点外面等路径关掉而漏了复位，残留的录制标志会一直吞掉热键
    crate::app::panel_ui::reset_hotkey_recording();
    eprintln!(
        "[面板] 唤出（{}）→ 显示器 ({},{}) {}x{} 缩放 {:.2}，位置 ({},{}) 尺寸 {}x{}，取前台 {}，工具窗口 {}，Alt+Tab 图标 {}",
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
        if tool_ok { "成功" } else { "失败" },
        if icon_ok { "成功" } else { "失败" },
    );
}

/// 隐藏面板，并把隐藏前的位置尺寸写进记忆。`reason` 只用于日志。
pub fn hide(app: &App, platform: &dyn Platform, store: &impl GeometryStore, reason: &str) {
    let window = app.window();
    if !window.is_visible() {
        return;
    }
    // 面板藏了设置弹窗也会跟着关，顺带兜底复位热键录制标志
    crate::app::panel_ui::reset_hotkey_recording();

    // 锚定面板中心所在的显示器来记位置尺寸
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
    PANEL_VISIBLE.store(false, Ordering::SeqCst);
    eprintln!("[面板] 隐藏（{reason}）");
}

/// 取 Slint 窗口的 Win32 句柄。窗口实体是惰性创建的，show 之前或实体建好前取到的是 0。
pub(crate) fn hwnd_of(window: &slint::Window) -> isize {
    use raw_window_handle::HasWindowHandle as _;
    window
        .window_handle()
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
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
    fn hotkey_toggles_the_panel() {
        assert_eq!(action_for(ShowSource::Hotkey, false), PanelAction::Show);
        assert_eq!(action_for(ShowSource::Hotkey, true), PanelAction::Hide);
    }

    #[test]
    fn other_sources_never_hide_the_panel() {
        for source in [
            ShowSource::Tray,
            ShowSource::EdgeZone,
            ShowSource::SecondInstance,
            ShowSource::Startup,
        ] {
            assert_eq!(
                action_for(source, false),
                PanelAction::Show,
                "{source:?} 面板隐藏时"
            );
            assert_eq!(
                action_for(source, true),
                PanelAction::Show,
                "{source:?} 面板显示时"
            );
        }
    }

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
        counter.pop();
        assert!(!counter.has_popup_open());
        counter.push();
        counter.reset();
        assert!(!counter.has_popup_open());
    }

    #[test]
    fn focus_loss_hides_only_when_the_user_went_elsewhere() {
        assert!(should_hide_on_focus_loss(false, false, false));
        assert!(!should_hide_on_focus_loss(true, false, false));
        assert!(!should_hide_on_focus_loss(false, true, false));
        assert!(!should_hide_on_focus_loss(true, true, false));
        // 按 Win 录热键会弹开始菜单抢走焦点，不算用户点去了别处
        assert!(!should_hide_on_focus_loss(false, false, true));
        assert!(!should_hide_on_focus_loss(true, true, true));
    }

    #[test]
    fn monitor_helpers_accept_the_shared_types() {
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
