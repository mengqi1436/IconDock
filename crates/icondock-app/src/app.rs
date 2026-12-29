//! 程序编排：创建面板、托盘、热键、热区窗口，接好回调并进入主事件循环。
//!
//! 界面组件只能在主线程碰（`slint::Weak` 不能跨线程传）。热键、第二实例等其它线程
//! 发来的唤出请求先放进 [`ShowRequest`]，由主线程定时器取走处理。

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Timer, TimerMode};

use icondock_core::model::Settings;
use icondock_core::platform::Platform;

use crate::edge_zone::EdgeZoneSet;
use crate::geometry::JsonGeometryStore;
use crate::hotkey;
use crate::panel::{self, PopupCounter};
use crate::tray;
use crate::App;

pub mod panel_ui;

/// 唤出面板的来源（用于日志）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowSource {
    Tray,
    Hotkey,
    EdgeZone,
    SecondInstance,
    /// 双击启动后直接显示面板
    Startup,
}

impl ShowSource {
    fn code(self) -> u8 {
        match self {
            ShowSource::Tray => 1,
            ShowSource::Hotkey => 2,
            ShowSource::EdgeZone => 3,
            ShowSource::SecondInstance => 4,
            ShowSource::Startup => 5,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(ShowSource::Tray),
            2 => Some(ShowSource::Hotkey),
            3 => Some(ShowSource::EdgeZone),
            4 => Some(ShowSource::SecondInstance),
            5 => Some(ShowSource::Startup),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ShowSource::Tray => "托盘",
            ShowSource::Hotkey => "热键",
            ShowSource::EdgeZone => "顶边热区",
            ShowSource::SecondInstance => "第二实例",
            ShowSource::Startup => "启动",
        }
    }
}

/// 跨线程唤出请求槽：任意线程放入，主线程定时器取走，全程无锁。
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

    /// 放入唤出请求；还没被消费的旧请求会被覆盖，以最后一次为准。
    pub fn request(&self, source: ShowSource) {
        self.code.store(source.code(), Ordering::SeqCst);
    }

    pub fn take(&self) -> Option<ShowSource> {
        ShowSource::from_code(self.code.swap(0, Ordering::SeqCst))
    }
}

const SHOW_POLL_INTERVAL: Duration = Duration::from_millis(50);
const FULLSCREEN_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// 创建全部界面组件并进入主事件循环，在这里常驻到退出。
pub fn run(platform: Arc<dyn Platform>, requests: Arc<ShowRequest>) -> Result<(), Box<dyn Error>> {
    eprintln!(
        "[启动] 编排开始：系统构建号 {}，界面语言 {}",
        platform.os_build_number(),
        platform.system_language()
    );

    let app = App::new()?;
    // Slint 窗口首次 show 时才真正创建，先藏起来设好的位置和尺寸才会在创建时一次生效
    let _ = app.window().hide();

    let store = JsonGeometryStore::new(&platform.data_dirs()?.config);
    let paused = Arc::new(AtomicBool::new(false));
    let popups = PopupCounter::shared();

    panel_ui::attach(
        &app,
        Arc::clone(&platform),
        Rc::clone(&popups),
        store.clone(),
    )?;

    // Esc 按层级处理：确认框 > 重命名框 > 清空搜索 > 隐藏面板（handle_esc 已处理就不再隐藏）
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        app.on_esc_pressed(move || {
            if let Some(app) = app_weak.upgrade() {
                if !panel_ui::handle_esc() {
                    panel::hide(&app, platform.as_ref(), &store, "Esc");
                }
            }
        });
    }

    // 面板失焦时隐藏（热区窗口的失焦不会走到这里）；自己的弹窗开着或前台仍是本进程时不算点到别处。
    // 外部拖入的文件从 DroppedFile 转给面板，因为 Slint 的 DropArea 收不到从资源管理器拖来的文件。
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        let popups = Rc::clone(&popups);
        app.window()
            .on_winit_window_event(move |slint_window, event| {
                // 窗口一创建就装上样式守卫，赶在界面库第一次重写扩展样式之前
                slint_window.with_winit_window(|winit_window| {
                    use raw_window_handle::HasWindowHandle as _;
                    if let Ok(handle) = winit_window.window_handle() {
                        if let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw() {
                            icondock_platform::install_style_guard(win32.hwnd.get());
                        }
                    }
                });
                if let winit::event::WindowEvent::DroppedFile(path) = event {
                    panel_ui::dropped_file(path.clone());
                }
                if matches!(event, winit::event::WindowEvent::Focused(false))
                // set_tool_window 为刷新任务栏状态做藏显重估时也会触发失焦，这种失焦不能隐藏面板
                && !icondock_platform::tool_window_reshow_active()
                && panel::should_hide_on_focus_loss(
                    popups.has_popup_open(),
                    platform.foreground_is_ours(),
                    panel_ui::hotkey_recording_active(),
                ) {
                    if let Some(app) = app_weak.upgrade() {
                        panel::hide(&app, platform.as_ref(), &store, "失焦");
                    }
                }
                EventResult::Propagate
            });
    }

    // 注册全局热键；失败（如被占用）不致命，还能用托盘和热区唤出
    let hotkey_setting = panel_ui::current_hotkey_setting();
    let handle = hotkey::install(Arc::clone(&requests), Arc::clone(&paused), &hotkey_setting);
    eprintln!(
        "[热键] {} {}",
        hotkey_setting.to_display(),
        if handle.is_registered() {
            "注册成功"
        } else {
            "未注册（唤出仍可走热区与托盘图标；托盘图标可以在设置里关掉）"
        }
    );
    panel_ui::install_hotkey(handle);

    let zones = Rc::new(RefCell::new(EdgeZoneSet::new(Arc::clone(&requests))));
    {
        let platform = Arc::clone(&platform);
        let zones = Rc::clone(&zones);
        let rebuild_result = zones.borrow_mut().rebuild(platform.as_ref());
        match rebuild_result {
            Ok(count) => eprintln!("[热区] 就绪，{} 块显示器", count),
            Err(error) => eprintln!("[热区] 建立失败：{error}；顶边唤出不可用"),
        }
    }

    // Windows 只在窗口隐藏时重新评估任务栏按钮。show() 只是登记显示，窗口实体要等事件循环回调才建，
    // 所以赶在面板首次显示前（30 毫秒）、窗口刚建好还藏着时写好属主和工具窗口样式，不占任务栏也不进 Alt+Tab。
    // 每秒的全屏轮询里还会兜底再补写。
    let tool_window_timer = Timer::default();
    {
        tool_window_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(30),
            move || {
                // 枚举本进程所有顶层窗口统一处理，避免漏掉登记不到句柄的弹窗
                let n = icondock_platform::apply_tool_window_to_process_windows();
                eprintln!("[窗口] 属主与工具窗口样式已设，{n} 个窗口");
            },
        );
    }

    // 托盘左键唤出、右键退出；设置里可关掉图标，关掉后退出走面板空白处的右键菜单。
    // 程序常驻不靠托盘图标，靠下面的 run_event_loop_until_quit。
    let mut tray = {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        tray::TrayIcon::new(
            move || {
                if let Some(app) = app_weak.upgrade() {
                    panel::show(&app, platform.as_ref(), &store, ShowSource::Tray);
                }
            },
            // 走正常退出流程，确保删掉运行中标记并释放单实例锁
            || {
                let _ = slint::quit_event_loop();
            },
        )
    };
    if panel_ui::tray_icon_setting() {
        tray.set_shown(true)?;
        eprintln!("[托盘] 图标已就绪");
    } else {
        eprintln!("[托盘] 按设置不显示图标，退出走面板空白处的右键菜单");
    }
    panel_ui::install_tray(tray);

    // 自动更新：启动 1 分钟后首查，之后每 15 分钟一次（设置关闭则不启动）。
    // 放在托盘和热区建好之后再启动：更新就绪会退出事件循环，别在初始化半途退出。
    start_update_checker(&platform);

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
                // 热键是开关：已显示就收起，隐藏才唤出。可见性只有主线程查得准，所以在这里判断。
                match panel::action_for(source, panel::panel_visible()) {
                    panel::PanelAction::Show => {
                        panel::show(&app, platform.as_ref(), &store, source);
                    }
                    panel::PanelAction::Hide => {
                        panel::hide(&app, platform.as_ref(), &store, source.name());
                    }
                }
            }
        });
    }

    let fullscreen_poll = Timer::default();
    {
        let platform = Arc::clone(&platform);
        let paused = Arc::clone(&paused);
        let zones = Rc::clone(&zones);
        fullscreen_poll.start(TimerMode::Repeated, FULLSCREEN_POLL_INTERVAL, move || {
            // 每秒兜底补写工具窗口样式：界面库显隐和最小化时会重写扩展样式，热区重建的新窗口也要补
            let _ = icondock_platform::apply_tool_window_to_process_windows();
            let should_pause = panel::should_pause_for_fullscreen(
                platform.foreground_is_fullscreen(),
                platform.foreground_process_name().as_deref(),
                // 排除进程列表暂未开放，先传空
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

    // 双击启动后直接显示面板：放进请求槽，事件循环跑起来后由 50 毫秒轮询走统一显示路径消费
    requests.request(ShowSource::Startup);

    eprintln!("[启动] 进入事件循环（常驻开始）");
    // 必须用 run_event_loop_until_quit：普通事件循环在窗口全隐藏、托盘图标也关掉时会自己结束进程，
    // 而这个循环只在 quit_event_loop（托盘退出、面板右键退出、更新就绪）时才退出。
    slint::run_event_loop_until_quit()?;
    eprintln!("[退出] 事件循环结束");
    Ok(())
}

/// 启动自动更新检查器。失败只是没自动更新，不影响主程序。
/// 安装包启动后在等本进程退出，所以收到 Ready 后主线程要马上退出事件循环，
/// 走 `run` 的正常出口删运行中标记、释放单实例锁。
fn start_update_checker(platform: &Arc<dyn Platform>) {
    let dirs = match platform.data_dirs() {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("[更新] 拿不到数据目录：{error}；自动更新不启动");
            return;
        }
    };
    let settings = match icondock_core::storage::load_settings(&dirs.config) {
        Ok(outcome) => outcome.into_value(),
        Err(error) => {
            eprintln!("[更新] 读取设置失败：{error}；按默认值继续");
            Settings::default()
        }
    };
    let download_dir = dirs.local.join("update");
    if let Err(error) = std::fs::create_dir_all(&download_dir) {
        eprintln!(
            "[更新] 建不了下载目录 {}：{error}；自动更新不启动",
            download_dir.display()
        );
        return;
    }
    let config = crate::update::UpdateConfig {
        download_dir,
        auto_update: settings.auto_update,
        ..crate::update::UpdateConfig::default()
    };
    crate::update::spawn(
        config,
        Box::new(|event| {
            // 回调在后台线程触发，操作界面和退出循环必须切回主线程
            let _ = slint::invoke_from_event_loop(move || match event {
                crate::update::UpdateEvent::Downloading { version } => {
                    eprintln!("[更新] 正在后台下载新版本 {version}");
                }
                crate::update::UpdateEvent::Failed { release_page } => {
                    eprintln!("[更新] 自动更新失败，可以手动下载：{release_page}");
                }
                crate::update::UpdateEvent::Ready { version } => {
                    eprintln!("[更新] 新版本 {version} 已就绪，退出让更新器完成替换");
                    let _ = slint::quit_event_loop();
                }
            });
        }),
        Arc::new(|| !panel::panel_visible()),
    );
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
            ShowSource::Startup,
        ] {
            slot.request(source);
            assert_eq!(slot.take(), Some(source));
        }
    }
}
