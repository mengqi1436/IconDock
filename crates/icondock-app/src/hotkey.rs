//! 全局热键 `Ctrl+Alt+Space`（方案 4.1）。
//!
//! global-hotkey 的 manager 要在跑着消息泵的线程上创建，所以装在主线程。
//! 事件回调里不碰 Slint 组件（`slint::Weak` 不是 `Send`），只往
//! [`ShowRequest`] 原子槽里置一次请求，由主线程的事件定时器消费。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::app::{ShowRequest, ShowSource};

/// 默认热键串，后续里程碑做成可配置。
pub const DEFAULT_HOTKEY: &str = "ctrl+alt+space";

/// 注册好的热键。manager 必须活到程序退出，放下时注销热键。
pub struct Hotkey {
    _manager: Option<GlobalHotKeyManager>,
    /// 是否注册成功。被别的程序占用时为 false：热键唤出不可用，
    /// 但热区与托盘不受影响（方案 4.1 要求"注册失败时热区不受影响"）。
    pub registered: bool,
}

impl Hotkey {
    pub fn is_registered(&self) -> bool {
        self.registered
    }
}

/// 创建 manager 并注册默认热键，接好事件回调。进程里只调用一次
/// （`set_event_handler` 是全局单次设置）。
pub fn install(requests: Arc<ShowRequest>, paused: Arc<AtomicBool>) -> Hotkey {
    let manager = match GlobalHotKeyManager::new() {
        Ok(manager) => Some(manager),
        Err(error) => {
            eprintln!("[热键] manager 创建失败：{error}；热键唤出不可用");
            None
        }
    };
    let Some(manager) = manager else {
        return Hotkey {
            _manager: None,
            registered: false,
        };
    };

    // 默认热键串是编译期常量，解析失败属于程序员错误
    let hotkey: HotKey = DEFAULT_HOTKEY.parse().expect("内置默认热键串必须可解析");
    let registered = match manager.register(hotkey) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("[热键] {DEFAULT_HOTKEY} 注册失败（可能被其他程序占用）：{error}");
            false
        }
    };

    let hotkey_id = hotkey.id();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.id != hotkey_id || event.state != HotKeyState::Pressed {
            return;
        }
        // 前台全屏时热键不响应（方案 4.1）
        if paused.load(Ordering::SeqCst) {
            return;
        }
        requests.request(ShowSource::Hotkey);
    }));

    Hotkey {
        _manager: Some(manager),
        registered,
    }
}
