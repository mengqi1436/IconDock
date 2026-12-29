//! 顶边热区：每块显示器顶边中央放一条热区窗口，鼠标停留满一定时间唤出面板。
//! 停留计时是纯逻辑（[`DwellTracker`]），窗口创建与管理在 [`EdgeZoneSet`]。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, PhysicalPosition, PhysicalSize, Timer, TimerMode};

use icondock_core::platform::{Monitor, Platform};

use crate::app::{ShowRequest, ShowSource};
use crate::EdgeHotzone;

pub const DWELL_THRESHOLD_MS: u64 = 200;
/// 停留检测的轮询间隔（毫秒）
pub const POLL_INTERVAL_MS: u64 = 20;
/// 热区窗口高度（物理像素）
pub const ZONE_HEIGHT: u32 = 2;

/// 鼠标停留判定：进入开始计时、离开清零，每次停留满阈值只触发一次。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DwellTracker {
    /// 进入时刻（单调毫秒时钟）；None 表示当前不在热区里
    entered_at_ms: Option<u64>,
    /// 本次停留是否已触发过；离开再进来才重新计时
    fired: bool,
}

impl DwellTracker {
    pub fn on_entered(&mut self, now_ms: u64) {
        self.entered_at_ms = Some(now_ms);
        self.fired = false;
    }

    pub fn on_exited(&mut self) {
        self.entered_at_ms = None;
    }

    /// 停留在区内满 threshold_ms 且本次还没触发过时返回 true（只返回这一次）。
    pub fn poll(&mut self, now_ms: u64, threshold_ms: u64) -> bool {
        match self.entered_at_ms {
            Some(entered_at)
                if !self.fired && now_ms.saturating_sub(entered_at) >= threshold_ms =>
            {
                self.fired = true;
                true
            }
            _ => false,
        }
    }
}

/// 热区位置与宽度：所在显示器顶边中央，宽为屏宽三分之一。返回物理像素 `(x, y, 宽)`。
pub fn zone_geometry(monitor: &Monitor) -> (i32, i32, u32) {
    let width = (monitor.bounds.width / 3).max(1);
    let x = monitor.bounds.x + (monitor.bounds.width - width) / 2;
    (x, monitor.bounds.y, width as u32)
}

/// 全部热区窗口的集合，只能在主线程使用。
pub struct EdgeZoneSet {
    zones: Vec<EdgeHotzone>,
    trackers: Rc<RefCell<Vec<DwellTracker>>>,
    /// Timer 一被释放计时就停，所以必须一直持有这个字段（哪怕从不读它）
    #[allow(dead_code)]
    poll_timer: Timer,
    clock_origin: Instant,
}

impl EdgeZoneSet {
    /// 创建集合并启动停留轮询；热区窗口由 [`EdgeZoneSet::rebuild`] 创建。
    pub fn new(request: Arc<ShowRequest>) -> Self {
        let clock_origin = Instant::now();
        let trackers: Rc<RefCell<Vec<DwellTracker>>> = Rc::new(RefCell::new(Vec::new()));
        let poll_timer = Timer::default();

        {
            let trackers = Rc::clone(&trackers);
            let origin = clock_origin;
            poll_timer.start(
                TimerMode::Repeated,
                Duration::from_millis(POLL_INTERVAL_MS),
                move || {
                    let now = origin.elapsed().as_millis() as u64;
                    let mut hit = false;
                    for tracker in trackers.borrow_mut().iter_mut() {
                        if tracker.poll(now, DWELL_THRESHOLD_MS) {
                            hit = true;
                        }
                    }
                    if hit {
                        request.request(ShowSource::EdgeZone);
                    }
                },
            );
        }

        Self {
            zones: Vec::new(),
            trackers,
            poll_timer,
            clock_origin,
        }
    }

    /// 按当前显示器列表创建或刷新热区窗口并显示，返回窗口数量。数量变了才销毁重建。
    pub fn rebuild(
        &mut self,
        platform: &dyn Platform,
    ) -> Result<usize, Box<dyn std::error::Error>> {
        let monitors = platform.monitors()?;

        // 显示器数量没变时复用原窗口（挪位置再 show），不销毁重建：新建窗口一出来就是可见的且带 APPWINDOW 样式，
        // 补写工具窗口样式慢半拍，任务栏按钮会先闪一下（比如游戏 Alt+Tab 切出、热区从全屏恢复时）。
        if !self.zones.is_empty() && self.zones.len() == monitors.len() {
            for (zone, monitor) in self.zones.iter().zip(monitors.iter()) {
                let slint_window = zone.window();
                let (x, y, width) = zone_geometry(monitor);
                slint_window.set_position(PhysicalPosition::new(x, y));
                slint_window.set_size(PhysicalSize::new(width, ZONE_HEIGHT));
                let _ = slint_window.show();
                // 兜底再补一次样式与属主，防被界面库重写
                icondock_platform::set_tool_window(crate::panel::hwnd_of(slint_window));
            }
            return Ok(self.zones.len());
        }

        // 先释放旧窗口再建新的，免得同一位置叠两个窗口闪一下
        self.zones.clear();
        self.trackers.borrow_mut().clear();

        let origin = self.clock_origin;
        for monitor in monitors {
            let index = self.trackers.borrow().len();
            self.trackers.borrow_mut().push(DwellTracker::default());

            let window = EdgeHotzone::new()?;
            let (x, y, width) = zone_geometry(&monitor);
            let slint_window = window.window();
            slint_window.set_position(PhysicalPosition::new(x, y));
            slint_window.set_size(PhysicalSize::new(width, ZONE_HEIGHT));

            {
                let trackers = Rc::clone(&self.trackers);
                window.on_entered(move || {
                    if let Some(tracker) = trackers.borrow_mut().get_mut(index) {
                        tracker.on_entered(origin.elapsed().as_millis() as u64);
                    }
                });
            }
            {
                let trackers = Rc::clone(&self.trackers);
                window.on_exited(move || {
                    if let Some(tracker) = trackers.borrow_mut().get_mut(index) {
                        tracker.on_exited();
                    }
                });
            }

            window.show()?;
            // 界面库新建窗口默认带 APPWINDOW 且登记即可见，必须立刻补属主和工具窗口样式并装守卫：
            // 等每秒兜底轮询来补就太晚了，那空档里任务栏按钮会冒出来
            icondock_platform::set_tool_window(crate::panel::hwnd_of(window.window()));
            self.zones.push(window);
            eprintln!(
                "[热区] 显示器 ({},{}) {}x{} 顶边中央 {}x{}",
                monitor.bounds.x,
                monitor.bounds.y,
                monitor.bounds.width,
                monitor.bounds.height,
                width,
                ZONE_HEIGHT
            );
        }
        Ok(self.zones.len())
    }

    /// 全屏暂停：隐藏全部热区窗口，并清掉进行中的停留计时。
    pub fn hide_for_fullscreen(&mut self) {
        for zone in &self.zones {
            let _ = zone.window().hide();
        }
        for tracker in self.trackers.borrow_mut().iter_mut() {
            tracker.on_exited();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::platform::Rect;

    fn monitor(x: i32, width: i32) -> Monitor {
        Monitor {
            bounds: Rect {
                x,
                y: 0,
                width,
                height: 1080,
            },
            scale_factor: 1.0,
            is_primary: x == 0,
        }
    }

    fn tracker_with_enter(now: u64) -> DwellTracker {
        let mut tracker = DwellTracker::default();
        tracker.on_entered(now);
        tracker
    }

    #[test]
    fn fast_passes_do_not_fire() {
        let mut tracker = tracker_with_enter(1_000);
        assert!(!tracker.poll(1_000 + 10, 200), "10 毫秒的掠过不该触发");
        assert!(!tracker.poll(1_000 + 199, 200), "差 1 毫秒也不该触发");
    }

    #[test]
    fn dwelling_fires_exactly_once_at_the_threshold() {
        let mut tracker = tracker_with_enter(1_000);
        assert!(tracker.poll(1_200, 200), "满 200 毫秒触发");
        assert!(!tracker.poll(1_400, 200), "同一停留只触发一次");
        assert!(!tracker.poll(2_000, 200), "不离开就不再触发");
    }

    #[test]
    fn leaving_resets_and_reentry_restarts_the_clock() {
        let mut tracker = tracker_with_enter(1_000);
        assert!(!tracker.poll(1_050, 200));
        tracker.on_exited();
        assert!(!tracker.poll(1_300, 200), "离开后旧计时作废");

        tracker.on_entered(2_000);
        assert!(!tracker.poll(2_100, 200), "重新进入要重新计时");
        assert!(tracker.poll(2_200, 200));
    }

    #[test]
    fn exit_cancels_a_pending_trigger_even_at_the_boundary() {
        let mut tracker = tracker_with_enter(500);
        assert!(tracker.poll(700, 200));
        tracker.on_exited();
        assert!(!tracker.poll(900, 200), "已触发过的停留清零后不能再触发");
    }

    #[test]
    fn zero_threshold_fires_immediately() {
        let mut tracker = tracker_with_enter(10_000);
        assert!(tracker.poll(10_000, 0));
    }

    #[test]
    fn zone_sits_centered_on_the_top_edge() {
        let (x, y, width) = zone_geometry(&monitor(0, 1920));
        assert_eq!(
            (x, y, width),
            (640, 0, 640),
            "顶边中央：x 和宽度都是屏宽的三分之一"
        );
    }

    #[test]
    fn zone_on_a_left_monitor_keeps_negative_x() {
        let (x, _, _) = zone_geometry(&monitor(-1920, 1920));
        assert_eq!(x, -1920 + 640);
    }

    #[test]
    fn zone_width_rounds_down_when_not_divisible() {
        // 宽 1000 时三分之一取整是 333，居中偏移 (1000-333)/2 也是 333
        let (x, _, width) = zone_geometry(&monitor(0, 1000));
        assert_eq!((x, width), (333, 333));
    }
}
