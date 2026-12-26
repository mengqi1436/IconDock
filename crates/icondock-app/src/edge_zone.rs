//! 顶边热区：每块显示器一个窗口（方案 4.1），鼠标在顶边中央停留满 200 毫秒唤出面板。
//!
//! "停留判定"拆成 [`DwellTracker`] 纯逻辑，单元测试不碰窗口；
//! [`EdgeZoneSet`] 只做窗口的创建、布局与回调接线。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, PhysicalPosition, PhysicalSize, Timer, TimerMode};

use icondock_core::platform::{Monitor, Platform};

use crate::app::{ShowRequest, ShowSource};
use crate::EdgeHotzone;

/// 停留阈值（方案 4.1：停留 200 毫秒触发）
pub const DWELL_THRESHOLD_MS: u64 = 200;
/// 计时轮询间隔。够细，快速掠过（远小于阈值）不可能误触发
pub const POLL_INTERVAL_MS: u64 = 20;
/// 热区窗口高度，物理像素（方案 4.1：高 2 像素）
pub const ZONE_HEIGHT: u32 = 2;

/// 一路鼠标的停留判定：进入开始计时，离开清零，满阈值只触发一次。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DwellTracker {
    /// 进入时刻（任意单调毫秒时钟）。`None` 表示当前不在热区里。
    entered_at_ms: Option<u64>,
    /// 本次停留是否已经触发过；离开再进入才重新武装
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

    /// 轮询一次。只有"停留在区内且从未触发、距进入已满阈值"才返回 true，且只返回一次。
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

    /// 热区窗口是否正被鼠标悬停。目前只有测试用，正式路径走 `poll`。
    #[allow(dead_code)]
    pub fn is_inside(&self) -> bool {
        self.entered_at_ms.is_some()
    }
}

/// 一个热区窗口的位置与宽度：所在显示器顶边中央，宽为屏宽的三分之一。
/// 返回 `(x, y, 宽)`，物理像素。
pub fn zone_geometry(monitor: &Monitor) -> (i32, i32, u32) {
    let width = (monitor.bounds.width / 3).max(1);
    let x = monitor.bounds.x + (monitor.bounds.width - width) / 2;
    (x, monitor.bounds.y, width as u32)
}

/// 全部热区窗口的集合。只在界面线程上使用。
pub struct EdgeZoneSet {
    zones: Vec<EdgeHotzone>,
    trackers: Rc<RefCell<Vec<DwellTracker>>>,
    /// 20 毫秒一次的轮询计时器。句柄必须留在这里：Timer 被放下时计时就停了，
    /// 所以这个"从未读取"的字段是刻意保留的
    #[allow(dead_code)]
    poll_timer: Timer,
    clock_origin: Instant,
}

impl EdgeZoneSet {
    /// 建立集合并启动轮询。窗口要等 [`EdgeZoneSet::rebuild`] 才创建。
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

    /// 按当前显示器列表重建全部热区窗口并显示，返回窗口数量。
    /// 全屏恢复、显示器增减、分辨率变化之后都整个重建，比逐个修补简单可靠。
    pub fn rebuild(
        &mut self,
        platform: &dyn Platform,
    ) -> Result<usize, Box<dyn std::error::Error>> {
        let monitors = platform.monitors()?;

        // 显示器数量没变时窗口实体都还活着（全屏暂停只是隐藏过）：更新位置并重新
        // 显示即可，绝不销毁重建——新建实体的首拍扩展样式带着 APPWINDOW 且登记即可见，
        // 落位永远慢 show 一拍，Shell 评估的那一下就是任务栏按钮闪现（魔兽世界
        // Alt+Tab 切出的场景，explorer 正在重绘任务栏时窗口期更长）
        if !self.zones.is_empty() && self.zones.len() == monitors.len() {
            for (zone, monitor) in self.zones.iter().zip(monitors.iter()) {
                let slint_window = zone.window();
                let (x, y, width) = zone_geometry(monitor);
                slint_window.set_position(PhysicalPosition::new(x, y));
                slint_window.set_size(PhysicalSize::new(width, ZONE_HEIGHT));
                let _ = slint_window.show();
                // 幂等兜底：样式与属主早已就位，这里只是防某一路被界面库重写过
                icondock_platform::set_tool_window(crate::panel::hwnd_of(slint_window));
            }
            return Ok(self.zones.len());
        }

        // 先 drop 旧窗口再建新的：同位置重复显示两次会闪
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
            // 界面库建实体时的初始扩展样式带着 APPWINDOW（内部标志写死），登记即可见：
            // 立刻落位属主与工具窗口样式并装上守卫，赶在 Shell 评估这一拍之前；
            // 兜底枚举最长要等一秒才追上，那一秒的按钮就是任务栏上的闪现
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
        assert!(!tracker.is_inside());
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
        // 1000/3 = 333，居中偏移 (1000-333)/2 = 333
        let (x, _, width) = zone_geometry(&monitor(0, 1000));
        assert_eq!((x, width), (333, 333));
    }
}
