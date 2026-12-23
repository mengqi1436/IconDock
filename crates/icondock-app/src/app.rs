//! 程序编排：创建面板、托盘、热键、热区窗口，接好回调，跑主事件循环（方案 7.2）。
//!
//! 只有一个 UI 线程：托盘、热键 manager、热区窗口都在这个线程创建。
//! 跨线程来源（热键消息、第二实例）通过 [`ShowRequest`] 原子槽把请求带进来，
//! 主线程的轮询定时器消费后再操作 Slint 组件——`slint::Weak` 不是 `Send`，
//! 不能直接跨线程携带。

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Timer, TimerMode};

use icondock_core::platform::Platform;

use crate::edge_zone::EdgeZoneSet;
use crate::geometry::JsonGeometryStore;
use crate::hotkey;
use crate::panel::{self, PopupCounter};
use crate::tray;
use crate::App;

/// 唤出面板的来源，用于运行日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowSource {
    /// 托盘左键
    Tray,
    /// 全局热键
    Hotkey,
    /// 顶边热区停留
    EdgeZone,
    /// 第二个实例转发来的显示请求
    SecondInstance,
}

impl ShowSource {
    fn code(self) -> u8 {
        match self {
            ShowSource::Tray => 1,
            ShowSource::Hotkey => 2,
            ShowSource::EdgeZone => 3,
            ShowSource::SecondInstance => 4,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(ShowSource::Tray),
            2 => Some(ShowSource::Hotkey),
            3 => Some(ShowSource::EdgeZone),
            4 => Some(ShowSource::SecondInstance),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ShowSource::Tray => "托盘",
            ShowSource::Hotkey => "热键",
            ShowSource::EdgeZone => "顶边热区",
            ShowSource::SecondInstance => "第二实例",
        }
    }
}

/// 跨线程的唤出请求槽：任意线程置入，主线程定时器取走。
/// 用单个原子字编码来源，不引入锁。
#[derive(Debug, Default)]
pub struct ShowRequest {
    code: AtomicU8,
}

impl ShowRequest {
    pub fn new() -> Self {
        Self {
            code: AtomicU8::new(0),
        }
    }

    /// 置入一次唤出请求。尚有未消费的请求时以最后一次为准。
    pub fn request(&self, source: ShowSource) {
        self.code.store(source.code(), Ordering::SeqCst);
    }

    /// 取走挂起的请求；没有挂起请求时返回 `None`。
    pub fn take(&self) -> Option<ShowSource> {
        ShowSource::from_code(self.code.swap(0, Ordering::SeqCst))
    }
}

/// 唤出请求槽的轮询周期。50 毫秒对人是即时的，空转成本可以忽略。
const SHOW_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// 全屏暂停的轮询周期（方案 7.2：一秒一次）。
const FULLSCREEN_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// 组装全部界面组件与触发源并进入事件循环。程序在这里常驻到退出。
pub fn run(platform: Arc<dyn Platform>, requests: Arc<ShowRequest>) -> Result<(), Box<dyn Error>> {
    eprintln!(
        "[启动] 编排开始：系统构建号 {}，界面语言 {}",
        platform.os_build_number(),
        platform.system_language()
    );

    let app = App::new()?;
    // 面板先藏好：Slint 窗口是惰性创建的，首次 show 之前设置的物理位置与尺寸
    // 会在窗口实体创建时一次性生效（G1 探针实测路径）
    let _ = app.window().hide();

    let store = JsonGeometryStore::new(&platform.data_dirs()?.config);
    let paused = Arc::new(AtomicBool::new(false));
    let popups = PopupCounter::shared();

    // Esc 隐藏（面板里的 FocusScope 已用 forward-focus 拿到键盘，show 后还会再收一次）
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        app.on_esc_pressed(move || {
            if let Some(app) = app_weak.upgrade() {
                panel::hide(&app, platform.as_ref(), &store, "Esc");
            }
        });
    }

    // 失焦隐藏。只挂面板窗口自己的事件过滤器，热区窗口的焦点变化不会走到这里；
    // 自有弹出物（右键菜单、文件对话框）开着时忽略失焦（方案 7.2）
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        let popups = Rc::clone(&popups);
        app.window().on_winit_window_event(move |_window, event| {
            if matches!(event, winit::event::WindowEvent::Focused(false))
                && !popups.has_popup_open()
            {
                if let Some(app) = app_weak.upgrade() {
                    panel::hide(&app, platform.as_ref(), &store, "失焦");
                }
            }
            EventResult::Propagate
        });
    }

    // 全局热键。注册失败不致命：托盘与热区照常（方案 4.1）
    let _hotkey = hotkey::install(Arc::clone(&requests), Arc::clone(&paused));
    eprintln!(
        "[热键] Ctrl+Alt+Space {}",
        if _hotkey.is_registered() {
            "注册成功"
        } else {
            "未注册（唤出仍可走热区与托盘）"
        }
    );

    // 顶边热区：每块显示器一个
    let zones = Rc::new(RefCell::new(EdgeZoneSet::new(Arc::clone(&requests))));
    {
        let platform = Arc::clone(&platform);
        let zones = Rc::clone(&zones);
        // 先把结果从 RefMut 里拿出来再 match，借用立刻结束
        let rebuild_result = zones.borrow_mut().rebuild(platform.as_ref());
        match rebuild_result {
            Ok(count) => eprintln!("[热区] 就绪，{} 块显示器", count),
            Err(error) => eprintln!("[热区] 建立失败：{error}；顶边唤出不可用"),
        }
    }

    // 托盘：左键唤出面板。组件句柄必须持有到事件循环结束，放下它托盘图标就没了；
    // 托盘图标活着，run_event_loop 也不会因为面板隐藏而退出
    let _tray = {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        tray::create(move || {
            if let Some(app) = app_weak.upgrade() {
                panel::show(&app, platform.as_ref(), &store, ShowSource::Tray);
            }
        })?
    };
    eprintln!("[托盘] 图标已就绪");

    // 消费跨线程唤出请求（热键、第二实例走原子槽；托盘与热区回调本来就在主线程，
    // 但统一走槽可以让"唤出"只有一个入口）
    let show_poll = Timer::default();
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        let requests = Arc::clone(&requests);
        show_poll.start(TimerMode::Repeated, SHOW_POLL_INTERVAL, move || {
            let Some(source) = requests.take() else {
                return;
            };
            if let Some(app) = app_weak.upgrade() {
                panel::show(&app, platform.as_ref(), &store, source);
            }
        });
    }

    // 全屏暂停轮询：前台全屏时隐藏热区、热键置为不响应；恢复后重建热区
    let fullscreen_poll = Timer::default();
    {
        let platform = Arc::clone(&platform);
        let paused = Arc::clone(&paused);
        let zones = Rc::clone(&zones);
        fullscreen_poll.start(TimerMode::Repeated, FULLSCREEN_POLL_INTERVAL, move || {
            let should_pause = panel::should_pause_for_fullscreen(
                platform.foreground_is_fullscreen(),
                platform.foreground_process_name().as_deref(),
                // 用户排除列表现在为空，后续里程碑从设置读取
                &[],
            );
            if paused.swap(should_pause, Ordering::SeqCst) == should_pause {
                return;
            }
            if should_pause {
                zones.borrow_mut().hide_for_fullscreen();
                eprintln!("[全屏] 前台全屏：隐藏热区、暂停热键");
            } else {
                let mut zones = zones.borrow_mut();
                if let Err(error) = zones.rebuild(platform.as_ref()) {
                    eprintln!("[全屏] 热区恢复失败：{error}");
                } else {
                    eprintln!("[全屏] 全屏结束：热区已恢复");
                }
            }
        });
    }

    eprintln!("[启动] 进入事件循环（常驻开始）");
    slint::run_event_loop()?;
    eprintln!("[退出] 事件循环结束");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_through_the_slot() {
        let slot = ShowRequest::new();
        assert_eq!(slot.take(), None, "空槽不该有请求");

        slot.request(ShowSource::Hotkey);
        assert_eq!(slot.take(), Some(ShowSource::Hotkey));
        assert_eq!(slot.take(), None, "取走即清空");
    }

    #[test]
    fn last_request_wins_and_every_source_round_trips() {
        let slot = ShowRequest::new();
        slot.request(ShowSource::Tray);
        slot.request(ShowSource::SecondInstance);
        assert_eq!(slot.take(), Some(ShowSource::SecondInstance));

        for source in [
            ShowSource::Tray,
            ShowSource::Hotkey,
            ShowSource::EdgeZone,
            ShowSource::SecondInstance,
        ] {
            slot.request(source);
            assert_eq!(slot.take(), Some(source));
        }
    }
}
