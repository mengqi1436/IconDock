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

use icondock_core::model::Settings;
use icondock_core::platform::Platform;

use crate::edge_zone::EdgeZoneSet;
use crate::geometry::JsonGeometryStore;
use crate::hotkey;
use crate::panel::{self, PopupCounter};
use crate::tray;
use crate::App;

/// 面板界面：应用状态、网格、搜索、右键菜单、拖动排序、添加与属性窗口。
pub mod panel_ui;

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
    /// 双击启动后的首次显示（2026-12-24 拍板：启动后直接显示面板；常驻标志默认是托盘图标，
    /// 设置里可以关掉，窗口不占任务栏按钮）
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

    // M4：面板界面状态与回调（读配置、网格、搜索、菜单、拖动），内部启动首次应用库扫描
    panel_ui::attach(
        &app,
        Arc::clone(&platform),
        Rc::clone(&popups),
        store.clone(),
    )?;

    // Esc 分层：确认框 > 重命名框 > 搜索清空 > 隐藏面板（panel_ui::handle_esc 返回是否已消费）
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

    // 失焦隐藏。只挂面板窗口自己的事件过滤器，热区窗口的焦点变化不会走到这里；
    // 自己的弹出物开着、或者前台仍是本进程（右键菜单弹着）时不算点到了别处（方案 7.2）；
    // 资源管理器拖入的文件经 DroppedFile 转发给面板界面（方案 4.4，Slint DropArea 收不到外部拖入）
    {
        let app_weak = app.as_weak();
        let platform = Arc::clone(&platform);
        let store = store.clone();
        let popups = Rc::clone(&popups);
        app.window()
            .on_winit_window_event(move |slint_window, event| {
                // 窗口实体一出现就把样式守卫装上，赶在界面库第一次重写扩展样式之前（幂等）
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
                // 藏显重估那一拍的失焦是 set_tool_window 自己造成的，不算点到别处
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

    // 全局热键。组合从设置读取（attach 已载入），注册失败不致命：托盘与热区照常（方案 4.1）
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
    // 句柄移交面板状态保管，热键行的初始注册状态也在这里写进界面
    panel_ui::install_hotkey(handle);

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

    // 四个窗口的工具窗口样式与属主（不占任务栏、不进 Alt+Tab）要等窗口实体建好才能写：
    // 启动路径里的 show() 只是登记显示，实体要等事件循环回调才创建。按微软任务栏文档，
    // Shell 只在窗口隐藏时重新评估按钮，所以赶在面板首次显示（启动请求 50 毫秒后）之前、
    // 窗口实体刚创建还隐藏着的这一拍写：面板、添加窗口、属性窗口一次到位；热区窗口
    // 登记时就是可见的，补写时由 set_tool_window 自己藏一下再显示，让 Shell 重估。
    // 全屏轮询里每秒兜底（rebuild 的新窗口与实体尚未就绪的都靠它）
    let tool_window_timer = Timer::default();
    {
        tool_window_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(30),
            move || {
                // 枚举本进程全部顶层窗口统一处理：不只面板与热区，添加窗口与属性窗口的
                // 实体其实也在这时建好了，句柄登记表拿不到它们，枚举能一处不落
                let n = icondock_platform::apply_tool_window_to_process_windows();
                eprintln!("[窗口] 属主与工具窗口样式已设，{n} 个窗口");
            },
        );
    }

    // 托盘：左键唤出面板，右键菜单的"退出"结束事件循环。设置里可以关掉图标：关掉时组件
    // 被放掉，图标随之从通知区域移除，退出改走面板空白处的右键菜单。
    // 程序常驻不靠托盘图标：下面进事件循环用的是 run_event_loop_until_quit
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
            // 走 run 的正常出口：运行中标记与单实例锁都会收拾好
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
    // 移交面板状态保管：设置里拨开关时作用在它上面
    panel_ui::install_tray(tray);

    // 自动更新（方案 9.3）：启动 1 分钟后第一次检查，之后每 15 分钟，设置里关了就不启动。
    // 放在托盘之后：检查器就绪时会退出事件循环，那时托盘、热区都已经建好，不会半途而废
    start_update_checker(&platform);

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
                // 热键是切换键：面板已经显示着就收起。可见性只有主线程问得到，
                // 所以这个判断放在取请求的地方，不放发请求的热键回调里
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

    // 全屏暂停轮询：前台全屏时隐藏热区、热键置为不响应；恢复后重建热区
    let fullscreen_poll = Timer::default();
    {
        let platform = Arc::clone(&platform);
        let paused = Arc::clone(&paused);
        let zones = Rc::clone(&zones);
        fullscreen_poll.start(TimerMode::Repeated, FULLSCREEN_POLL_INTERVAL, move || {
            // 兜底补写工具窗口样式：界面库每次显隐、最小化都会按缓存整体重写扩展样式，
            // 工具窗口位要靠重新补，热区 rebuild 的新窗口实体也要等事件循环下一轮才建好。
            // 已全部就位时补写是幂等的空操作，代价是每秒读几次样式
            // 每秒兜底：界面库新建的窗口（热区 rebuild 的、显示后又被重写样式的）都补上
            // 属主与工具窗口样式；属主已在时是幂等空操作
            let _ = icondock_platform::apply_tool_window_to_process_windows();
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

    // 双击启动后面板直接显示（2026-12-24 拍板：启动后直接显示面板，窗口不占任务栏；
    // 常驻标志默认是托盘图标，设置里可以关掉）。
    // 请求放进槽里，事件循环开始后由 50 毫秒轮询消费，与热键、第二实例走同一条显示路径
    requests.request(ShowSource::Startup);

    eprintln!("[启动] 进入事件循环（常驻开始）");
    // 常驻程序：没有任何窗口可见、托盘图标也被设置关掉时，事件循环照样运行，
    // 只在 quit_event_loop 被调用时退出（托盘菜单、面板右键菜单的"退出"，或更新就绪）
    slint::run_event_loop_until_quit()?;
    eprintln!("[退出] 事件循环结束");
    Ok(())
}

/// 启动自动更新检查器。任何一步出问题都只是没有自动更新，不影响程序运行。
///
/// 检查器在后台线程上发事件，这里经 `invoke_from_event_loop` 转回主线程。新版本就绪时
/// 检查器已经启动了更新器进程，它在等旧进程退出，所以主线程要马上退出事件循环，
/// 走 `run` 的正常出口把运行中标记和单实例锁收拾干净。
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
    let target_exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("[更新] 拿不到程序自身路径：{error}；自动更新不启动");
            return;
        }
    };
    let config = crate::update::UpdateConfig {
        download_dir,
        target_exe,
        auto_update: settings.auto_update,
        ..crate::update::UpdateConfig::default()
    };
    crate::update::spawn(
        config,
        Box::new(|event| {
            // 事件在后台线程上到；主线程的界面与退出都要回事件循环里做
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
