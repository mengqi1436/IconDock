//! 右键菜单的动作编号与按目标类型的可用性（方案 4.7）。
//!
//! 编号与 `ui/app.slint` 里菜单项回调的参数一一对应，改任何一边都要同步另一边。

use icondock_core::model::{SystemTool, Target};

/// 菜单动作编号（与 app.slint 的 `menu-action(int)` 参数一致）。
pub mod action {
    pub const OPEN: i32 = 1;
    pub const RUN_AS_ADMIN_ONCE: i32 = 2;
    pub const TOGGLE_ALWAYS_ADMIN: i32 = 3;
    pub const RENAME: i32 = 4;
    pub const CHANGE_ICON: i32 = 5;
    pub const OPEN_LOCATION: i32 = 6;
    pub const PROPERTIES: i32 = 7;
    pub const SORT_BY_NAME: i32 = 8;
    pub const REMOVE_FROM_TAB: i32 = 9;
    pub const RELOCATE: i32 = 10;
    pub const OPEN_ADD_WINDOW: i32 = 11;
    pub const NEW_TAB: i32 = 12;
    pub const TAB_RENAME: i32 = 13;
    pub const TAB_DELETE: i32 = 14;

    // 分页空白处的右键菜单在界面侧直接弹出，Rust 不经手，"上次右键的是谁"可能还停在
    // 某个条目或标签上。所以它的项用独立编号，分派时不看上下文。
    pub const BLANK_ADD: i32 = 21;
    pub const BLANK_SORT_BY_NAME: i32 = 22;
    pub const BLANK_NEW_TAB: i32 = 23;
    // 退出入口不只在托盘菜单：设置里可以把托盘图标关掉，关掉之后从这里退出
    pub const BLANK_QUIT: i32 = 24;

    // 系统工具标签右键菜单里 15 个工具勾选项的起始编号，31..=45 按 SystemTool::ALL 顺序一一对应
    pub const TOOL_TOGGLE_FIRST: i32 = 31;
}

/// 需要看"上次右键的是谁"才能分派的动作编号。只给测试核对编号不重叠用。
#[cfg(test)]
const CONTEXT_DEPENDENT_ACTIONS: [i32; 14] = [
    action::OPEN,
    action::RUN_AS_ADMIN_ONCE,
    action::TOGGLE_ALWAYS_ADMIN,
    action::RENAME,
    action::CHANGE_ICON,
    action::OPEN_LOCATION,
    action::PROPERTIES,
    action::SORT_BY_NAME,
    action::REMOVE_FROM_TAB,
    action::RELOCATE,
    action::OPEN_ADD_WINDOW,
    action::NEW_TAB,
    action::TAB_RENAME,
    action::TAB_DELETE,
];

/// 分页空白处右键菜单的动作，不看上下文直接分派。返回 `None` 表示不是这个菜单的动作。
pub fn blank_menu_action(act: i32) -> Option<BlankMenuAction> {
    match act {
        action::BLANK_ADD => Some(BlankMenuAction::OpenAddWindow),
        action::BLANK_SORT_BY_NAME => Some(BlankMenuAction::SortByName),
        action::BLANK_NEW_TAB => Some(BlankMenuAction::NewTab),
        action::BLANK_QUIT => Some(BlankMenuAction::Quit),
        _ => None,
    }
}

/// 分页空白处右键菜单的一个动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlankMenuAction {
    OpenAddWindow,
    SortByName,
    NewTab,
    Quit,
}

/// 系统工具标签右键菜单里的工具勾选项动作，不看 `menu_ctx` 直接分派。
/// 31..=45 按 `SystemTool::ALL` 顺序映射；其余编号返回 `None`。
pub fn tool_menu_action(act: i32) -> Option<SystemTool> {
    if act < action::TOOL_TOGGLE_FIRST {
        return None;
    }
    SystemTool::ALL
        .get((act - action::TOOL_TOGGLE_FIRST) as usize)
        .copied()
}

/// 一个条目右键菜单的可用项。系统工具分页的条目（不是 `Target`）不走这里，
/// 由调用方直接给"全部关闭"的组合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryMenuOptions {
    /// 能否以管理员身份运行（只有快捷方式与文件）
    pub can_admin: bool,
    /// 有没有磁盘路径可以"打开所在位置"（快捷方式、文件、文件夹）
    pub has_path: bool,
    /// 有没有显示设置可改（重命名、更改图标、属性；系统工具没有）
    pub can_props: bool,
}

/// 按目标类型决定菜单项可用性：
/// 商店应用、网址、系统工具不支持管理员运行；打开所在位置只对有路径的类型可用。
pub fn entry_menu_options(target: &Target) -> EntryMenuOptions {
    EntryMenuOptions {
        can_admin: matches!(target, Target::Lnk { .. } | Target::File { .. }),
        has_path: matches!(
            target,
            Target::Lnk { .. } | Target::File { .. } | Target::Folder { .. }
        ),
        can_props: !matches!(target, Target::System { .. }),
    }
}

/// 系统工具执行前要不要程序自己弹确认框。
///
/// 方案 4.6 明确要求关机、重启、注销要确认；睡眠与休眠同样是有后果的动作，
/// 界面层统一加确认（比方案更保守，防止误触）。清空回收站用系统自己的确认框，不算。
pub fn tool_needs_confirmation(tool: SystemTool) -> bool {
    matches!(
        tool,
        SystemTool::Shutdown
            | SystemTool::Reboot
            | SystemTool::Logoff
            | SystemTool::Sleep
            | SystemTool::Hibernate
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::model::Display;

    #[test]
    fn 空白菜单的动作不与依赖上下文的动作重号() {
        // 重号的话，右键过条目之后再到空白处右键，动作会被分派给那个条目
        for blank in [
            action::BLANK_ADD,
            action::BLANK_SORT_BY_NAME,
            action::BLANK_NEW_TAB,
            action::BLANK_QUIT,
        ] {
            assert!(
                !CONTEXT_DEPENDENT_ACTIONS.contains(&blank),
                "空白处菜单的动作 {blank} 与条目或标签菜单重号"
            );
            assert!(blank_menu_action(blank).is_some());
        }
        // 依赖上下文的动作不会被当成空白菜单的动作
        for contextual in CONTEXT_DEPENDENT_ACTIONS {
            assert_eq!(blank_menu_action(contextual), None);
        }
        assert_eq!(blank_menu_action(99), None);
    }

    #[test]
    fn 空白菜单四个动作各归各位() {
        assert_eq!(
            blank_menu_action(action::BLANK_ADD),
            Some(BlankMenuAction::OpenAddWindow)
        );
        assert_eq!(
            blank_menu_action(action::BLANK_SORT_BY_NAME),
            Some(BlankMenuAction::SortByName)
        );
        assert_eq!(
            blank_menu_action(action::BLANK_NEW_TAB),
            Some(BlankMenuAction::NewTab)
        );
        assert_eq!(
            blank_menu_action(action::BLANK_QUIT),
            Some(BlankMenuAction::Quit)
        );
    }

    #[test]
    fn 工具菜单编号段不与其它动作重号且十五个工具一一对应() {
        assert_eq!(SystemTool::ALL.len(), 15);
        for (i, tool) in SystemTool::ALL.into_iter().enumerate() {
            let act = action::TOOL_TOGGLE_FIRST + i as i32;
            assert_eq!(
                tool_menu_action(act),
                Some(tool),
                "第 {i} 个工具应映射到 {act}"
            );
            assert!(
                !CONTEXT_DEPENDENT_ACTIONS.contains(&act),
                "工具菜单动作 {act} 与条目或标签菜单重号"
            );
            assert_eq!(
                blank_menu_action(act),
                None,
                "工具菜单动作 {act} 被当成空白菜单动作"
            );
        }
        for end in [0, 14, 24, 30, 46, 99, -1] {
            assert_eq!(tool_menu_action(end), None, "{end} 不在工具菜单编号段内");
        }
        for contextual in CONTEXT_DEPENDENT_ACTIONS {
            assert_eq!(tool_menu_action(contextual), None);
        }
    }

    #[test]
    fn 菜单动作编号全域互斥且与slint菜单字面量一致() {
        // 属性：任意整数编号上 blank / tool / 依赖上下文 三类分派互斥，工具段严格一一对应
        let mut state = 0x4D45_4E55u64;
        let candidates = (0..2000)
            .map(|i| match i {
                0 => i32::MIN,
                1 => i32::MAX,
                2..=202 => i - 102,
                _ => {
                    state ^= state >> 12;
                    state ^= state << 25;
                    state ^= state >> 27;
                    state.wrapping_mul(0x2545_F491_4F6C_DD1D) as i32
                }
            })
            .collect::<Vec<_>>();
        for act in candidates {
            let is_blank = blank_menu_action(act).is_some();
            let is_tool = tool_menu_action(act).is_some();
            let is_ctx = CONTEXT_DEPENDENT_ACTIONS.contains(&act);
            assert!(
                u8::from(is_blank) + u8::from(is_tool) + u8::from(is_ctx) <= 1,
                "动作 {act} 被多个类别同时认领"
            );
            if let Some(tool) = tool_menu_action(act) {
                let idx = act - action::TOOL_TOGGLE_FIRST;
                assert!((0..15).contains(&idx));
                assert_eq!(
                    tool,
                    SystemTool::ALL[idx as usize],
                    "工具编号须按 ALL 顺序一一对应"
                );
            }
        }
        assert!(blank_menu_action(action::TOOL_TOGGLE_FIRST).is_none());
        for (act, want) in [
            (action::BLANK_ADD, BlankMenuAction::OpenAddWindow),
            (action::BLANK_SORT_BY_NAME, BlankMenuAction::SortByName),
            (action::BLANK_NEW_TAB, BlankMenuAction::NewTab),
            (action::BLANK_QUIT, BlankMenuAction::Quit),
        ] {
            assert_eq!(
                blank_menu_action(act),
                Some(want),
                "blank 动作 {act} 映射串位"
            );
        }

        // Slint 自绘菜单硬编码 action 与 Rust 常量同步：分隔线 action=0 且 line=true，业务项反之
        let slint = include_str!("../../../ui/app.slint");
        let entries_of = |marker: &str| -> Vec<(i32, bool)> {
            let start = slint.find(marker).expect("找到菜单定义");
            let rest = &slint[start..];
            let body = &rest[rest.find("entries: [").unwrap()..];
            let body = &body[..body.find("];").unwrap()];
            body.split('{')
                .filter(|part| part.contains("action:"))
                .map(|part| {
                    let after = part.split_once("action:").unwrap().1.trim_start();
                    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                    (digits.parse().unwrap(), part.contains("line: true"))
                })
                .collect()
        };
        let blank = entries_of("blank-menu := ContextMenu");
        let mut blank_acts: Vec<i32> = blank.iter().map(|x| x.0).filter(|&a| a != 0).collect();
        blank_acts.sort();
        assert_eq!(blank_acts, vec![21, 22, 23, 24]);
        for (act, line) in &blank {
            assert_eq!(
                *line,
                *act == 0,
                "分隔线/业务项的 action 与 line 标志不一致"
            );
            assert_eq!(blank_menu_action(*act).is_some(), *act != 0);
        }
        let entry = entries_of("entry-menu := ContextMenu");
        assert!(entry.iter().any(|x| x.0 != 0));
        for (act, line) in entry {
            assert_eq!(line, act == 0, "entry-menu 分隔线标志");
            assert!(
                act == 0 || CONTEXT_DEPENDENT_ACTIONS.contains(&act),
                "entry-menu 编号 {act} 不在上下文集合"
            );
            assert_eq!(tool_menu_action(act), None);
            assert_eq!(blank_menu_action(act), None);
        }
    }

    fn target_of(tool: SystemTool) -> Target {
        Target::System { tool }
    }

    #[test]
    fn 只有快捷方式与文件能提权() {
        let cases = [
            (
                Target::Lnk {
                    path: "C:\\a.lnk".into(),
                    display: Display::default(),
                    resolved: None,
                },
                true,
            ),
            (
                Target::File {
                    path: "C:\\a.exe".into(),
                    display: Display::default(),
                },
                true,
            ),
            (
                Target::Folder {
                    path: "C:\\d".into(),
                    display: Display::default(),
                },
                false,
            ),
            (
                Target::Appx {
                    aumid: "X!Y".into(),
                    display: Display::default(),
                },
                false,
            ),
            (
                Target::Url {
                    url: "https://a.dev".into(),
                    display: Display::default(),
                },
                false,
            ),
        ];
        for (target, expected) in cases {
            assert_eq!(
                entry_menu_options(&target).can_admin,
                expected,
                "{target:?}"
            );
        }
    }

    #[test]
    fn 打开所在位置只对有路径的类型可用() {
        for (target, expected) in [
            (
                Target::Lnk {
                    path: "C:\\a.lnk".into(),
                    display: Display::default(),
                    resolved: None,
                },
                true,
            ),
            (
                Target::File {
                    path: "C:\\a.txt".into(),
                    display: Display::default(),
                },
                true,
            ),
            (
                Target::Folder {
                    path: "C:\\d".into(),
                    display: Display::default(),
                },
                true,
            ),
            (
                Target::Appx {
                    aumid: "X!Y".into(),
                    display: Display::default(),
                },
                false,
            ),
            (
                Target::Url {
                    url: "https://a.dev".into(),
                    display: Display::default(),
                },
                false,
            ),
        ] {
            assert_eq!(entry_menu_options(&target).has_path, expected, "{target:?}");
        }
    }

    #[test]
    fn 系统工具没有任何显示设置入口() {
        for tool in SystemTool::ALL {
            let options = entry_menu_options(&target_of(tool));
            assert!(!options.can_props, "{tool:?}");
            assert!(!options.can_admin, "{tool:?}");
            assert!(!options.has_path, "{tool:?}");
        }
        // 对照：普通目标有显示设置入口
        assert!(
            entry_menu_options(&Target::Folder {
                path: "C:\\d".into(),
                display: Display::default(),
            })
            .can_props
        );
    }

    #[test]
    fn 有后果的系统工具都要确认() {
        for tool in [SystemTool::Shutdown, SystemTool::Reboot, SystemTool::Logoff] {
            assert!(tool_needs_confirmation(tool), "{tool:?}");
        }
        // 界面层比 core 的 needs_confirmation 更保守：睡眠与休眠也确认
        for tool in [SystemTool::Sleep, SystemTool::Hibernate] {
            assert!(tool_needs_confirmation(tool), "{tool:?}");
        }
        // 无害的常用工具不确认
        for tool in [
            SystemTool::ThisPc,
            SystemTool::RecycleBin,
            SystemTool::EmptyRecycleBin,
            SystemTool::Lock,
        ] {
            assert!(!tool_needs_confirmation(tool), "{tool:?}");
        }
    }
}
