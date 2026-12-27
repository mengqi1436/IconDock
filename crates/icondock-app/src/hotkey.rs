//! 全局热键：组合从设置读取，支持运行时换绑（方案 4.1，2026-12-25 拍板）。
//!
//! global-hotkey 的 manager 要在跑着消息泵的线程上创建，所以装在主线程。
//! 事件回调里不碰 Slint 组件（`slint::Weak` 不是 `Send`），只往
//! [`ShowRequest`] 原子槽里置一次请求，由主线程的事件定时器消费。
//!
//! 换绑通道是 [`HotkeyHandle::rebind`]：先注销旧键再注册新键，注册失败时
//! 回退原键（第一轮拍板：回退旧热键 + 界面红字提示）。设置气泡的录制交互在
//! 界面层（panel_ui），这里提供纯判定函数 [`capture`]：把 Slint 按键事件的
//! text 与修饰位归一成录制结果，可单测。录制态由 [`HotkeyHandle::set_recording`]
//! 标记，事件回调据此吞掉当前热键，不唤出面板。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use icondock_core::model::{self, Hotkey as HotkeySetting};

use crate::app::{ShowRequest, ShowSource};

/// Slint 的按键 text 里代表修饰键自身的字符（i-slint-common 的 key_codes 表）。
/// 录制时只按到修饰键不算完成，继续等主键。Win 键（Meta）也在其中：
/// 按下 Win 只进入等待，松开时还没有主键才提示不可用。
const MODIFIER_TEXTS: [&str; 8] = [
    "\u{0010}", // Shift
    "\u{0011}", // Control
    "\u{0012}", // Alt
    "\u{0013}", // AltGr
    "\u{0015}", // 右 Shift
    "\u{0016}", // 右 Control
    "\u{0017}", // Win（左）
    "\u{0018}", // Win（右）
];

/// Esc 在 Slint 的按键 text 里的值（`Key.Escape`）。
const ESCAPE_TEXT: &str = "\u{001b}";

/// 左右 Win 键在 Slint 的按键 text 里的值（`Key.Meta` / `Key.MetaR`）。
const META_TEXTS: [&str; 2] = ["\u{0017}", "\u{0018}"];

/// 注册好的热键与换绑通道。manager 必须活到程序退出，放下时注销热键。
pub struct HotkeyHandle {
    manager: Option<GlobalHotKeyManager>,
    /// 是否注册成功。被别的程序占用时为 false：热键唤出不可用，
    /// 但热区与托盘不受影响（方案 4.1 要求"注册失败时热区不受影响"）。
    registered: bool,
    /// 当前注册着的组合。回退的基准；None 表示没有注册成功过。
    current: Option<HotKey>,
    /// 与事件回调共享：录制期间按下热键不唤出面板（气泡在收新组合）。
    recording: Arc<AtomicBool>,
    /// 与事件回调共享：当前生效热键的 id，0 表示没有生效的热键。
    active_id: Arc<AtomicU32>,
}

impl HotkeyHandle {
    pub fn is_registered(&self) -> bool {
        self.registered
    }

    /// 进入或退出录制态。录制期间当前热键被事件回调吞掉，不唤出面板。
    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::SeqCst);
    }

    /// 录制是否进行中（面板失焦隐藏的豁免条件之一）。
    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::SeqCst)
    }

    /// 换绑到新组合：注销旧键、注册新键；注册失败时回退原键。
    /// 返回 Err 表示新键没绑上（旧键是否保住了看 `is_registered`）。
    pub fn rebind(&mut self, cfg: &HotkeySetting) -> Result<(), String> {
        let Some(manager) = &self.manager else {
            return Err("热键服务不可用".to_owned());
        };
        let Some(new) = to_global(cfg) else {
            return Err("此键无法使用".to_owned());
        };
        // 组合没变就不折腾：注销再注册同一键在系统层不是原子操作
        if self
            .current
            .is_some_and(|old| old.mods == new.mods && old.key == new.key)
        {
            return Ok(());
        }
        let old = self.current;
        if let Some(old) = old {
            if let Err(error) = manager.unregister(old) {
                // 注销失败说明旧键多半还注册着：中止换绑并按"旧键仍在"收场。
                // 继续注册的话，旧组合会在系统层残留到退出；失败回退路径还会
                // 因 old 实际注册着而 register 失败，把状态带偏成"基准丢失"
                eprintln!("[热键] 注销旧组合失败：{error}；本次换绑中止，旧组合继续生效");
                self.registered = true;
                self.active_id.store(old.id(), Ordering::SeqCst);
                return Err(error.to_string());
            }
            self.active_id.store(0, Ordering::SeqCst);
            self.registered = false;
        }
        match manager.register(new) {
            Ok(()) => {
                self.current = Some(new);
                self.registered = true;
                self.active_id.store(new.id(), Ordering::SeqCst);
                Ok(())
            }
            Err(error) => {
                eprintln!(
                    "[热键] {} 注册失败（可能被其他程序占用）：{error}",
                    cfg.to_display()
                );
                // 回退原键；回退也失败时热键彻底不可用，热区与托盘照常
                self.current = None;
                self.registered = false;
                if let Some(old) = old {
                    match manager.register(old) {
                        Ok(()) => {
                            self.current = Some(old);
                            self.registered = true;
                            self.active_id.store(old.id(), Ordering::SeqCst);
                        }
                        Err(restore_error) => {
                            eprintln!("[热键] 回退原组合也失败：{restore_error}");
                        }
                    }
                }
                Err(error.to_string())
            }
        }
    }
}

/// 创建 manager 并注册设置里的组合，接好事件回调。进程里只调用一次
/// （`set_event_handler` 是全局单次设置）。注册失败不致命：热区与托盘照常。
pub fn install(
    requests: Arc<ShowRequest>,
    paused: Arc<AtomicBool>,
    initial: &HotkeySetting,
) -> HotkeyHandle {
    let manager = match GlobalHotKeyManager::new() {
        Ok(manager) => Some(manager),
        Err(error) => {
            eprintln!("[热键] manager 创建失败：{error}；热键唤出不可用");
            None
        }
    };
    let Some(manager) = manager else {
        return HotkeyHandle {
            manager: None,
            registered: false,
            current: None,
            recording: Arc::new(AtomicBool::new(false)),
            active_id: Arc::new(AtomicU32::new(0)),
        };
    };

    // 设置里的组合解析不出来（settings.json 被手改坏了之类）时按默认组合兜底
    let hotkey = to_global(initial).unwrap_or_else(|| {
        eprintln!(
            "[热键] 设置里的组合 {} 解析不了，按默认 {} 注册",
            initial.to_display(),
            model::Hotkey::default().to_display()
        );
        default_hotkey()
    });
    let registered = match manager.register(hotkey) {
        Ok(()) => true,
        Err(error) => {
            eprintln!(
                "[热键] {} 注册失败（可能被其他程序占用）：{error}；唤出仍可走热区与托盘",
                initial.to_display()
            );
            false
        }
    };

    let active_id = Arc::new(AtomicU32::new(if registered { hotkey.id() } else { 0 }));
    let recording = Arc::new(AtomicBool::new(false));
    let handler_id = Arc::clone(&active_id);
    let handler_recording = Arc::clone(&recording);
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state != HotKeyState::Pressed || event.id != handler_id.load(Ordering::SeqCst) {
            return;
        }
        // 录制新组合期间按当前热键不唤出，避免打断录入（2026-12-25 拍板）
        if handler_recording.load(Ordering::SeqCst) {
            return;
        }
        // 前台全屏时热键不响应（方案 4.1）。打一行日志：用户"热键没反应"的
        // 报障多半是这条，日志能直接区分"没收到事件"与"全屏期间被吞"
        if paused.load(Ordering::SeqCst) {
            eprintln!("[热键] 全屏暂停期间按下热键，不响应");
            return;
        }
        // 发的是"切换"请求：面板隐藏着就显示，显示着就隐藏，由主线程按当下的可见性决定
        requests.request(ShowSource::Hotkey);
    }));

    HotkeyHandle {
        manager: Some(manager),
        registered,
        // 没注册成功就没有"当前键"，后续换绑的回退基准为空
        current: if registered { Some(hotkey) } else { None },
        recording,
        active_id,
    }
}

/// 默认组合（Ctrl+Alt+Space），settings 里的组合解析失败时兜底。
fn default_hotkey() -> HotKey {
    to_global(&HotkeySetting::default()).expect("内置默认组合必须可解析")
}

/// 设置里的热键组合 → global-hotkey 的 [`HotKey`]。主键名不在支持表里时为 None。
/// 修饰键直接构造，不走字符串解析：两边的键名格式本来就不一致。
pub fn to_global(cfg: &HotkeySetting) -> Option<HotKey> {
    let key = code_for_name(&cfg.key)?;
    let mut mods = Modifiers::empty();
    if cfg.ctrl {
        mods |= Modifiers::CONTROL;
    }
    if cfg.alt {
        mods |= Modifiers::ALT;
    }
    if cfg.shift {
        mods |= Modifiers::SHIFT;
    }
    if cfg.win {
        // Windows 上 Win 键就是 META
        mods |= Modifiers::META;
    }
    Some(HotKey::new(
        if mods.is_empty() { None } else { Some(mods) },
        key,
    ))
}

/// 录制中的按键判定结果（2026-12-25 第二轮拍板的规则）。
#[derive(Debug)]
pub enum CaptureOutcome {
    /// Esc：取消录制，旧绑定原样保留。
    Cancel,
    /// 只按了修饰键：留在录制态等主键。
    Waiting,
    /// 不可注册的键（导航键、控制键等表外键）。
    Unusable,
    /// 字母、数字与符号键没带任何修饰键。
    NeedModifier,
    /// 录成一组组合，可以拿去试注册。
    Combination(HotkeySetting),
}

/// 把 Slint 按键事件归一成录制结果。规则：字母/数字/符号键必须至少带一个
/// 修饰键（Ctrl/Alt/Shift/Win 任一），F1–F24 允许裸注册，其余键不可注册。
pub fn capture(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> CaptureOutcome {
    if text == ESCAPE_TEXT {
        return CaptureOutcome::Cancel;
    }
    if MODIFIER_TEXTS.contains(&text) {
        return CaptureOutcome::Waiting;
    }
    let Some((name, _code)) = key_def(text) else {
        return CaptureOutcome::Unusable;
    };
    let has_modifier = ctrl || alt || shift || win;
    // F1–F12 是唯一的裸键例外（拍板口径）；F13–F24 归"其余符号键"，要带修饰键
    let bare_allowed = name
        .strip_prefix('F')
        .and_then(|rest| rest.parse::<u32>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    if !has_modifier && !bare_allowed {
        return CaptureOutcome::NeedModifier;
    }
    CaptureOutcome::Combination(HotkeySetting {
        ctrl,
        alt,
        shift,
        win,
        key: name,
    })
}

/// 松开的键是不是 Win。录制态下按了 Win 又直接松开（没有等到主键）时，
/// 界面用它提示"此键无法使用"。
pub fn is_meta_release(text: &str) -> bool {
    META_TEXTS.contains(&text)
}

/// Slint 按键 text → (存储键名, 对应的物理键 Code)。字母、数字、F1–F24、
/// 空格与常用标点在表里；shift 变体（如 Shift+1 的 `!`）指向同一物理键，
/// 修饰位由录制时的实际按键状态决定。表外的键返回 None。
fn key_def(text: &str) -> Option<(String, Code)> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    // F1–F24 落在 U+F704..=U+F71B 私有区（i-slint-common 的 key_codes 表）
    if ('\u{F704}'..='\u{F71B}').contains(&c) {
        let n = c as u32 - 0xF703;
        return Some((format!("F{n}"), fkey_code(n)?));
    }
    if c == ' ' {
        return Some(("Space".to_owned(), Code::Space));
    }
    if c.is_ascii_alphabetic() {
        let upper = c.to_ascii_uppercase();
        return Some((upper.to_string(), letter_code(upper)?));
    }
    if c.is_ascii_digit() {
        return Some((c.to_string(), digit_code(c)?));
    }
    let name = match c {
        '-' | '_' => "-",
        '=' | '+' => "=",
        '[' | '{' => "[",
        ']' | '}' => "]",
        '\\' | '|' => "\\",
        ';' | ':' => ";",
        '\'' | '"' => "'",
        ',' | '<' => ",",
        '.' | '>' => ".",
        '/' | '?' => "/",
        '`' | '~' => "`",
        '!' => "!",
        '@' => "@",
        '#' => "#",
        '$' => "$",
        '%' => "%",
        '^' => "^",
        '&' => "&",
        '*' => "*",
        '(' => "(",
        ')' => ")",
        _ => return None,
    };
    Some((name.to_owned(), punct_code(c)?))
}

/// 设置里存的主键名 → [`Code`]。存储名与 [`key_def`] 生成的保持一致。
fn code_for_name(key: &str) -> Option<Code> {
    if key == "Space" {
        return Some(Code::Space);
    }
    // F 键名 "F1".."F24"
    if let Some(rest) = key.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            return fkey_code(n);
        }
    }
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    // 字母统一按大写存，也兼容小写的历史数据
    letter_code(c.to_ascii_uppercase())
        .or_else(|| digit_code(c))
        .or_else(|| punct_code(c))
}

fn letter_code(upper: char) -> Option<Code> {
    Some(match upper {
        'A' => Code::KeyA,
        'B' => Code::KeyB,
        'C' => Code::KeyC,
        'D' => Code::KeyD,
        'E' => Code::KeyE,
        'F' => Code::KeyF,
        'G' => Code::KeyG,
        'H' => Code::KeyH,
        'I' => Code::KeyI,
        'J' => Code::KeyJ,
        'K' => Code::KeyK,
        'L' => Code::KeyL,
        'M' => Code::KeyM,
        'N' => Code::KeyN,
        'O' => Code::KeyO,
        'P' => Code::KeyP,
        'Q' => Code::KeyQ,
        'R' => Code::KeyR,
        'S' => Code::KeyS,
        'T' => Code::KeyT,
        'U' => Code::KeyU,
        'V' => Code::KeyV,
        'W' => Code::KeyW,
        'X' => Code::KeyX,
        'Y' => Code::KeyY,
        'Z' => Code::KeyZ,
        _ => return None,
    })
}

fn digit_code(c: char) -> Option<Code> {
    Some(match c {
        '0' => Code::Digit0,
        '1' => Code::Digit1,
        '2' => Code::Digit2,
        '3' => Code::Digit3,
        '4' => Code::Digit4,
        '5' => Code::Digit5,
        '6' => Code::Digit6,
        '7' => Code::Digit7,
        '8' => Code::Digit8,
        '9' => Code::Digit9,
        _ => return None,
    })
}

fn fkey_code(n: u32) -> Option<Code> {
    Some(match n {
        1 => Code::F1,
        2 => Code::F2,
        3 => Code::F3,
        4 => Code::F4,
        5 => Code::F5,
        6 => Code::F6,
        7 => Code::F7,
        8 => Code::F8,
        9 => Code::F9,
        10 => Code::F10,
        11 => Code::F11,
        12 => Code::F12,
        13 => Code::F13,
        14 => Code::F14,
        15 => Code::F15,
        16 => Code::F16,
        17 => Code::F17,
        18 => Code::F18,
        19 => Code::F19,
        20 => Code::F20,
        21 => Code::F21,
        22 => Code::F22,
        23 => Code::F23,
        24 => Code::F24,
        _ => return None,
    })
}

/// 标点字符（裸的与 shift 变体都进这里）→ 物理键 Code。
fn punct_code(c: char) -> Option<Code> {
    Some(match c {
        '-' | '_' => Code::Minus,
        '=' | '+' => Code::Equal,
        '[' | '{' => Code::BracketLeft,
        ']' | '}' => Code::BracketRight,
        '\\' | '|' => Code::Backslash,
        ';' | ':' => Code::Semicolon,
        '\'' | '"' => Code::Quote,
        ',' | '<' => Code::Comma,
        '.' | '>' => Code::Period,
        '/' | '?' => Code::Slash,
        '`' | '~' => Code::Backquote,
        '!' => Code::Digit1,
        '@' => Code::Digit2,
        '#' => Code::Digit3,
        '$' => Code::Digit4,
        '%' => Code::Digit5,
        '^' => Code::Digit6,
        '&' => Code::Digit7,
        '*' => Code::Digit8,
        '(' => Code::Digit9,
        ')' => Code::Digit0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combination(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> HotkeySetting {
        match capture(text, ctrl, alt, shift, win) {
            CaptureOutcome::Combination(cfg) => cfg,
            other => panic!("{text:?} 应当录成组合，实际 {other:?}"),
        }
    }

    #[test]
    fn 设置默认组合可以转成全局热键() {
        let hk = to_global(&HotkeySetting::default()).expect("默认组合必须可转");
        assert_eq!(hk.key, Code::Space);
        assert_eq!(hk.mods, Modifiers::CONTROL | Modifiers::ALT);
        // 与旧实现相同的注册串解析结果一致（id 相同才能接上既有事件流）
        let parsed: HotKey = "ctrl+alt+space".parse().expect("解析不应失败");
        assert_eq!(hk.id(), parsed.id());
    }

    #[test]
    fn 组合转换覆盖各修饰位与主键表() {
        let cfg = HotkeySetting {
            ctrl: false,
            alt: false,
            shift: true,
            win: true,
            key: "F5".to_owned(),
        };
        let hk = to_global(&cfg).expect("F5 必须可转");
        assert_eq!(hk.key, Code::F5);
        assert_eq!(hk.mods, Modifiers::SHIFT | Modifiers::META);

        // 字母统一按大写存，小写的历史数据也能转
        assert_eq!(
            to_global(&HotkeySetting {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
                key: "a".to_owned(),
            })
            .expect("字母必须可转")
            .key,
            Code::KeyA
        );
        // 表外主键解析失败
        assert!(to_global(&HotkeySetting {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            key: "音".to_owned(),
        })
        .is_none());
        // 空表兜底
        assert!(to_global(&HotkeySetting {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            key: String::new(),
        })
        .is_none());
    }

    #[test]
    fn 主键名与物理键对照() {
        let cases = [
            ("Space", Code::Space),
            ("A", Code::KeyA),
            ("Z", Code::KeyZ),
            ("5", Code::Digit5),
            ("F1", Code::F1),
            ("F12", Code::F12),
            ("F24", Code::F24),
            ("-", Code::Minus),
            ("=", Code::Equal),
            ("/", Code::Slash),
            ("!", Code::Digit1),
            ("@", Code::Digit2),
            ("^", Code::Digit6),
        ];
        for (name, code) in cases {
            assert_eq!(code_for_name(name), Some(code), "键名 {name}");
        }
        assert_eq!(code_for_name("Win"), None);
        assert_eq!(code_for_name(""), None);
        assert_eq!(code_for_name("Tab"), None);
    }

    #[test]
    fn 录制规则按拍板执行() {
        // Esc 取消
        assert!(matches!(
            capture(ESCAPE_TEXT, true, true, true, true),
            CaptureOutcome::Cancel
        ));
        // 只按修饰键继续等
        for modifier in MODIFIER_TEXTS {
            assert!(
                matches!(
                    capture(modifier, false, false, false, false),
                    CaptureOutcome::Waiting
                ),
                "修饰键 {modifier:?} 应当继续等待"
            );
        }
        // 字母与数字裸按要修饰键；F1–F12 可以裸注册
        assert!(matches!(
            capture("a", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        assert!(matches!(
            capture("7", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        assert!(matches!(
            capture(" ", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        assert!(matches!(
            capture("!", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        // F 键的 text 是 U+F704..=U+F71B 私有区字符；F12 及以内裸注册
        assert!(matches!(
            capture("\u{F70F}", false, false, false, false),
            CaptureOutcome::Combination(_)
        ));
        // F13 起归"其余符号键"：裸按要修饰键（拍板口径 F1–F12）
        assert!(matches!(
            capture("\u{F710}", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        // 表外键：箭头（U+F700）、导航键（U+F729 Home）
        assert!(matches!(
            capture("\u{F700}", false, false, false, false),
            CaptureOutcome::Unusable
        ));
        assert!(matches!(
            capture("\u{F729}", false, false, false, false),
            CaptureOutcome::Unusable
        ));
    }

    #[test]
    fn 录到的组合保留修饰位并归一存储名() {
        // Ctrl+Alt+Space
        let cfg = combination(" ", true, true, false, false);
        assert_eq!(
            (cfg.ctrl, cfg.alt, cfg.shift, cfg.win),
            (true, true, false, false)
        );
        assert_eq!(cfg.key, "Space");
        // Shift+A：Slint 的 text 会给大写 A
        let cfg = combination("A", false, false, true, false);
        assert_eq!(cfg.key, "A");
        assert!(cfg.shift);
        // Shift+1 录成 "!"，shift 位照实记录
        let cfg = combination("!", false, false, true, false);
        assert_eq!(cfg.key, "!");
        assert!(cfg.shift);
        // Ctrl+Shift+F2 裸 F 键的组合
        let cfg = combination("\u{F705}", true, false, true, false);
        assert_eq!(cfg.key, "F2");
        // Win 当修饰键可用（拍板：Win 属于允许的修饰键）
        let cfg = combination("X", false, false, false, true);
        assert_eq!(cfg.key, "X");
        assert!(cfg.win);
        // 录成的组合必须能转回 global-hotkey
        for text in [" ", "A", "!", "\u{F705}", "X"] {
            let cfg = combination(text, true, false, false, false);
            assert!(to_global(&cfg).is_some(), "{} 应当可注册", cfg.to_display());
        }
    }

    #[test]
    fn win_松开判定只认两个_meta_text() {
        assert!(is_meta_release("\u{0017}"));
        assert!(is_meta_release("\u{0018}"));
        assert!(!is_meta_release("\u{0011}"));
        assert!(!is_meta_release("a"));
    }
}
