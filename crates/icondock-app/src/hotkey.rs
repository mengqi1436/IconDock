//! 全局热键：组合从设置读取，支持运行时换绑。
//!
//! global-hotkey 的 manager 必须在跑消息泵的主线程创建。热键事件回调里不能碰
//! Slint 组件，只往 [`ShowRequest`] 里放请求，交回主线程处理。
//!
//! 换绑走 [`HotkeyHandle::rebind`]：先注销旧键再注册新键，失败回退旧键。
//! [`capture`] 把 Slint 按键事件转成录制结果；录制期间由 set_recording 标记吞掉当前热键，不唤出面板。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use icondock_core::model::{self, Hotkey as HotkeySetting};

use crate::app::{ShowRequest, ShowSource};

/// Slint 用这些控制字符表示修饰键本身：录制时只按到它们说明还没按主键，继续等。
/// 包含左右 Win 键；单按 Win 不完成录制，松开时由界面提示此键不可用。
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

/// Slint 按键 text 里 Esc 的值（`Key.Escape`）。
const ESCAPE_TEXT: &str = "\u{001b}";

/// Slint 按键 text 里左右 Win 键的值（`Key.Meta` / `Key.MetaR`）。
const META_TEXTS: [&str; 2] = ["\u{0017}", "\u{0018}"];

/// 已注册的热键与换绑入口。manager 必须活到程序退出，释放时会注销热键。
pub struct HotkeyHandle {
    manager: Option<GlobalHotKeyManager>,
    /// 是否注册成功；false（比如组合被别的程序占用）时热键唤出不可用，但热区与托盘照常
    registered: bool,
    /// 当前生效的组合，换绑失败回退的基准；None 表示当前没注册上
    current: Option<HotKey>,
    /// 与事件回调共享：true 时按下当前热键不唤出面板
    recording: Arc<AtomicBool>,
    /// 与事件回调共享：当前生效热键的 id，0 表示没有生效的热键
    active_id: Arc<AtomicU32>,
}

impl HotkeyHandle {
    pub fn is_registered(&self) -> bool {
        self.registered
    }

    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::SeqCst);
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::SeqCst)
    }

    /// 换绑热键：注销旧键、注册新键，新键注册失败则尝试注册回旧键。
    /// 返回 Err 只代表新键没绑成，旧键有没有恢复要看 `is_registered`。
    pub fn rebind(&mut self, cfg: &HotkeySetting) -> Result<(), String> {
        let Some(manager) = &self.manager else {
            return Err("热键服务不可用".to_owned());
        };
        let Some(new) = to_global(cfg) else {
            return Err("此键无法使用".to_owned());
        };
        // 组合没变直接返回：注销再注册同一热键在系统里不是一步完成的，中间空档可能被别的程序抢走
        if self
            .current
            .is_some_and(|old| old.mods == new.mods && old.key == new.key)
        {
            return Ok(());
        }
        let old = self.current;
        if let Some(old) = old {
            if let Err(error) = manager.unregister(old) {
                // 旧键注销失败说明它多半还占着，必须中止换绑：硬注册新键会让旧组合残留到退出，
                // 后续失败回退时又会因为旧键已存在而报错，把状态搞乱。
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
                // 新键没绑上，尝试恢复旧键；旧键也恢复失败就只能靠托盘和热区唤出了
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

/// 创建 manager 并注册设置里的组合。进程里只能调一次（`set_event_handler` 全局只能设一次）。
/// 热键被占用导致注册失败不影响热区和托盘唤出。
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

    // 配置文件里的组合被改坏无法解析时，退回默认组合兜底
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
        // 录制新组合期间按到当前热键只吞掉不唤出，免得打断录入
        if handler_recording.load(Ordering::SeqCst) {
            return;
        }
        // 前台全屏时吞掉热键；打一行日志是为了用户报"热键没反应"时能分清是没收到事件还是被全屏拦截
        if paused.load(Ordering::SeqCst) {
            eprintln!("[热键] 全屏暂停期间按下热键，不响应");
            return;
        }
        // 只发切换请求不直接显隐：窗口是否可见只有主线程查得准，由主线程决定显示还是收起
        requests.request(ShowSource::Hotkey);
    }));

    HotkeyHandle {
        manager: Some(manager),
        registered,
        current: if registered { Some(hotkey) } else { None },
        recording,
        active_id,
    }
}

fn default_hotkey() -> HotKey {
    to_global(&HotkeySetting::default()).expect("内置默认组合必须可解析")
}

/// 把设置里的热键组合转成 global-hotkey 类型；主键不在支持表里返回 None。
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
        mods |= Modifiers::META;
    }
    Some(HotKey::new(
        if mods.is_empty() { None } else { Some(mods) },
        key,
    ))
}

/// 录制中一次按键的判定结果。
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

/// 把 Slint 按键事件归一成录制结果：字母/数字/符号必须至少带一个修饰键（Ctrl/Alt/Shift/Win 任一），
/// 只有 F1–F12 允许裸按（F13–F24 也要带修饰键），表外键不可注册。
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
    // 只有 F1–F12 允许不带修饰键裸按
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
    // Slint 的 F1–F24 按键字符落在私有区 U+F704..=U+F71B（见 i-slint-common 的 key_codes 表）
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
    // 统一按大写转，兼容旧配置里存的小写字母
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
        // 转换结果的 id 必须和字符串解析出的一致，否则接不上 global-hotkey 的事件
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
        assert!(to_global(&HotkeySetting {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            key: "音".to_owned(),
        })
        .is_none());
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
        assert!(matches!(
            capture(ESCAPE_TEXT, true, true, true, true),
            CaptureOutcome::Cancel
        ));
        for modifier in MODIFIER_TEXTS {
            assert!(
                matches!(
                    capture(modifier, false, false, false, false),
                    CaptureOutcome::Waiting
                ),
                "修饰键 {modifier:?} 应当继续等待"
            );
        }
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
        // F12 对应私有区字符 U+F70F，允许裸按
        assert!(matches!(
            capture("\u{F70F}", false, false, false, false),
            CaptureOutcome::Combination(_)
        ));
        // F13 对应 U+F710，裸按不带修饰键不行
        assert!(matches!(
            capture("\u{F710}", false, false, false, false),
            CaptureOutcome::NeedModifier
        ));
        // 表外键：方向键（U+F700）和 Home 导航键（U+F729）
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
        let cfg = combination(" ", true, true, false, false);
        assert_eq!(
            (cfg.ctrl, cfg.alt, cfg.shift, cfg.win),
            (true, true, false, false)
        );
        assert_eq!(cfg.key, "Space");
        // Shift+A 时 Slint 给的按键字符是大写 A
        let cfg = combination("A", false, false, true, false);
        assert_eq!(cfg.key, "A");
        assert!(cfg.shift);
        // Shift+1 时 Slint 给的是 "!"，shift 修饰位仍照实记录
        let cfg = combination("!", false, false, true, false);
        assert_eq!(cfg.key, "!");
        assert!(cfg.shift);
        let cfg = combination("\u{F705}", true, false, true, false);
        assert_eq!(cfg.key, "F2");
        let cfg = combination("X", false, false, false, true);
        assert_eq!(cfg.key, "X");
        assert!(cfg.win);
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
