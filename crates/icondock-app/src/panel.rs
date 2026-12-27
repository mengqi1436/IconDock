//! 面板窗口的显示与隐藏（方案 4.1 的"关闭"行与多显示器行为）。
//!
//! 两条实测结论在这里落地：
//! 1. `show()` 之后必须显式调用 `set_foreground_window`，否则键盘进不去、失焦事件也不来；
//! 2. 失焦隐藏只针对面板窗口自己，热区窗口的焦点变化不参与。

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

/// 面板现在是否显示着。更新检查器在后台线程读它：只有面板隐藏时才允许重启替换
/// （方案 9.3），所以用原子量而不是 Slint 的窗口状态（后者只能在主线程碰）。
static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);

/// 面板是否显示着。任何线程都可以调用。
pub fn panel_visible() -> bool {
    PANEL_VISIBLE.load(Ordering::SeqCst)
}

/// "自有弹出物计数"：面板因自己的文件对话框、添加窗口、属性窗口而失焦时计数大于零，
/// 就忽略这次失焦不隐藏（方案 7.2）。打开时 push、关闭时 pop，必须成对。
///
/// 右键菜单不走这个计数：它没有可靠的"已关闭"回调，压进去就一定漏掉 pop。菜单弹出时
/// 前台是本进程的菜单窗口，由 [`should_hide_on_focus_loss`] 的另一个条件放行。
#[derive(Debug, Default)]
pub struct PopupCounter {
    open_count: std::cell::Cell<u32>,
}

impl PopupCounter {
    /// 弹出物打开时加一。返回 `Rc` 包装方便在多个回调间共享。
    pub fn shared() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn push(&self) {
        self.open_count.set(self.open_count.get().saturating_add(1));
    }

    pub fn pop(&self) {
        self.open_count.set(self.open_count.get().saturating_sub(1));
    }

    /// 全部清零。漏掉的 pop 在面板下次显示时兜底。
    pub fn reset(&self) {
        self.open_count.set(0);
    }

    pub fn has_popup_open(&self) -> bool {
        self.open_count.get() > 0
    }
}

/// 面板收到失焦事件时要不要隐藏（方案 7.2）。三种情况不隐藏：
///
/// - 有自己的弹出物开着（文件对话框、添加窗口、属性窗口）；
/// - 前台窗口仍是本进程的，也就是右键菜单正弹着。用户点去别的程序时前台一定属于
///   别的进程，所以这一条不会把"点到了别处"误判成"还在自己人手里"。
/// - 正在录制全局热键：按 Win 这类系统键会把焦点抢走（开始菜单弹出），录制不能被
///   这样打断（2026-12-25 拍板：录到不可注册的键要停留录制态给提示）。
pub fn should_hide_on_focus_loss(
    popups_open: bool,
    foreground_is_ours: bool,
    hotkey_recording: bool,
) -> bool {
    !popups_open && !foreground_is_ours && !hotkey_recording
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

/// 一次唤出请求最终做什么。只有热键会得到"隐藏"：它是切换键，面板已经显示着就收起
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelAction {
    Show,
    Hide,
}

/// 面板隐藏着时任何来源都是显示。面板显示着时只有热键是收起：用户按它就是为了把面板
/// 叫出来或收回去，两种状态它都得管。其余来源（托盘左键、热区、第二实例、启动）在面板
/// 已显示时按"再显示一次"处理，行为与从前一致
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

    // 窗口尺寸用物理像素下发：跨屏缩放时 Slint 的逻辑像素按主屏折算，直接给物理值最稳
    let scale = effective_scale(monitor.scale_factor);
    let phys_w = physical_pixels(logical.width, scale).max(1.0) as u32;
    let phys_h = physical_pixels(logical.height, scale).max(1.0) as u32;

    let window = app.window();
    window.set_position(PhysicalPosition::new(position.x, position.y));
    window.set_size(PhysicalSize::new(phys_w, phys_h));
    // 显示之前就把属主与工具窗口样式落位（对齐 Rolan 的时序：Shell 从首个可见拍
    // 看到的就是 owned+TOOLWINDOW，按钮从源头不存在）。实体未建时句柄为 0，空过无害
    let _ = icondock_platform::set_tool_window(hwnd_of(window));
    if let Err(error) = app.show() {
        eprintln!("[面板] 显示失败：{error}");
        return;
    }
    PANEL_VISIBLE.store(true, Ordering::SeqCst);
    // 显示后立刻把键盘焦点收进 Esc 处理域，再向系统要前台
    app.invoke_focus_input();

    let hwnd = hwnd_of(window);
    // 最小化过的窗口要用还原而不是普通显示，否则还是一条最小化的小条躺在屏幕上
    let _ = icondock_platform::ensure_restored(hwnd);
    // 不占任务栏按钮（2026-12-24 拍板），Alt+Tab 的图标见 set_window_big_icon 的说明。
    // 显示前已落位过一次；实体当时还没建好的情况在这里补位，已就位时是幂等空操作
    let tool_ok = icondock_platform::set_tool_window(hwnd);
    let icon_ok = icondock_platform::set_window_big_icon(hwnd);
    let foreground_ok = icondock_platform::set_foreground_window(hwnd);
    if platform.os_build_number() >= 22621 {
        // 系统背景材质。失败（太旧或调用不可用）就忽略：面板自带半透明底色兜底
        let _ = icondock_platform::set_backdrop(hwnd, icondock_platform::Backdrop::Mica);
    }
    // 面板界面钩子：清弹出物计数、清搜索、按当前几何刷新（M4 接入）
    crate::app::panel_ui::panel_shown();
    // 能重新唤出说明设置气泡已经关过了：录制态在这里兜底复位，
    // 防感知不到的关闭路径（点外面自动收起等）残留标志把热键吞掉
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
    // 面板要藏了，设置气泡一定跟着关：录制态在这里兜底复位
    crate::app::panel_ui::reset_hotkey_recording();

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
    PANEL_VISIBLE.store(false, Ordering::SeqCst);
    eprintln!("[面板] 隐藏（{reason}）");
}

/// 从 Slint 窗口取 Win32 句柄。窗口是惰性创建的，`show()` 之前取到的是 0。
/// 窗口实体更要等事件循环回调才创建：热区窗口的工具窗口样式由启动后的补写负责，
/// 不在 rebuild 里当场取句柄。添加窗口、属性窗口在打开后也用它取句柄。
pub(crate) fn hwnd_of(window: &slint::Window) -> isize {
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
    fn hotkey_toggles_the_panel() {
        // 面板隐藏着：热键把它叫出来
        assert_eq!(action_for(ShowSource::Hotkey, false), PanelAction::Show);
        // 面板显示着：同一个键把它收回去
        assert_eq!(action_for(ShowSource::Hotkey, true), PanelAction::Hide);
    }

    #[test]
    fn other_sources_never_hide_the_panel() {
        // 托盘、热区、第二实例、启动都只是"显示"：面板已经显示着时再按也不收起，
        // 行为与热键会切换之前一致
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
        // 清零后重新计数不受之前的影响
        counter.push();
        counter.reset();
        assert!(!counter.has_popup_open());
    }

    #[test]
    fn focus_loss_hides_only_when_the_user_went_elsewhere() {
        // 什么都没开着、前台是别的程序：点到了别处，隐藏
        assert!(should_hide_on_focus_loss(false, false, false));
        // 自己的文件对话框、添加窗口开着：不隐藏
        assert!(!should_hide_on_focus_loss(true, false, false));
        // 右键菜单弹着（前台是本进程的菜单窗口）：不隐藏
        assert!(!should_hide_on_focus_loss(false, true, false));
        assert!(!should_hide_on_focus_loss(true, true, false));
        // 录制全局热键：按 Win 会把焦点抢给开始菜单，不能算"点到了别处"
        assert!(!should_hide_on_focus_loss(false, false, true));
        assert!(!should_hide_on_focus_loss(true, true, true));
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
