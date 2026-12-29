//! 布局操作的界面侧封装：拖入路径归类、系统工具列表、属性写回与保存。
//! 布局改动统一走 `icondock_core::layout_ops`，这里只处理 core 不管的界面侧细节。

use std::path::{Path, PathBuf};

use icondock_core::layout_ops;
use icondock_core::model::{IdGenerator, Layout, Settings, SystemTool, Target};
use icondock_core::storage::{self, StorageError};

/// Windows 目录下的资源管理器路径（"打开所在位置"带 `/select,` 用它）；Windows 不一定装在 C 盘。
pub fn explorer_in(windows_dir: &Path) -> PathBuf {
    windows_dir.join("explorer.exe")
}

pub fn explorer_path() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    Some(explorer_in(Path::new(&root)))
}

/// 拖入路径归类：`.lnk` 为快捷方式，文件夹为文件夹，其余为文件；扩展名不分大小写。
pub fn target_from_dropped(path: &Path, is_dir: bool) -> Option<Target> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let display = Default::default();
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        return Some(Target::Lnk {
            path: path.to_string_lossy().into_owned(),
            display,
            resolved: None,
        });
    }
    if is_dir {
        Some(Target::Folder {
            path: path.to_string_lossy().into_owned(),
            display,
        })
    } else {
        Some(Target::File {
            path: path.to_string_lossy().into_owned(),
            display,
        })
    }
}

/// 系统工具标签页按 `enabled_tools` 的顺序显示；拖动排序直接改这个列表。
pub fn enabled_tools(settings: &Settings) -> Vec<SystemTool> {
    settings.enabled_tools.clone()
}

/// 系统工具条目的界面 ID 前缀，带这个前缀的点击和右键按系统工具处理。
pub const SYSTEM_ENTRY_PREFIX: &str = "system:";

pub fn system_tool_of(entry_id: &str) -> Option<SystemTool> {
    let key = entry_id.strip_prefix(SYSTEM_ENTRY_PREFIX)?;
    SystemTool::ALL
        .iter()
        .copied()
        .find(|tool| tool.as_key() == key)
}

/// 系统工具返回图标标识给界面画矢量图标；其他目标返回空串。
pub fn tool_slug(target: &Target) -> &'static str {
    match target {
        Target::System { tool } => tool.as_key(),
        _ => "",
    }
}

pub fn system_entry_id(tool: SystemTool) -> String {
    format!("{SYSTEM_ENTRY_PREFIX}{}", tool.as_key())
}

/// 取第一个用户分页的 ID；没有时新建一个。
pub fn ensure_user_tab(layout: &mut Layout, ids: &mut IdGenerator) -> String {
    if let Some(tab) = layout.tabs.first() {
        return tab.id.clone();
    }
    layout_ops::create_tab(layout, ids)
}

pub fn update_display(
    layout: &mut Layout,
    target_id: &str,
    display: icondock_core::model::Display,
) -> Result<(), layout_ops::LayoutError> {
    layout_ops::update_target_display(layout, target_id, display)
}

/// 修改快捷方式或文件的目标路径；空路径、目标不存在或其他类型返回 false。
pub fn update_target_path(layout: &mut Layout, target_id: &str, new_path: &str) -> bool {
    let trimmed = new_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(target) = layout.targets.get_mut(target_id) else {
        return false;
    };
    match target {
        Target::Lnk { path, resolved, .. } => {
            if *path != trimmed {
                *path = trimmed.to_owned();
                // 路径变了，旧的解析结果作废，交给后台重算
                *resolved = None;
            }
            true
        }
        Target::File { path, .. } => {
            *path = trimmed.to_owned();
            true
        }
        _ => false,
    }
}

/// 保存前把设置里的面板项同步进布局，再原子写盘。
pub fn persist_layout(
    layout: &mut Layout,
    settings: &Settings,
    dir: &Path,
) -> Result<(), StorageError> {
    settings.sync_panel(&mut layout.panel);
    storage::save_layout(dir, layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::model::Display;

    #[test]
    fn 资源管理器在给定的系统目录下() {
        assert_eq!(
            explorer_in(Path::new(r"D:\WinNT")),
            PathBuf::from(r"D:\WinNT\explorer.exe")
        );
    }

    #[test]
    fn 本机的资源管理器路径取自系统环境变量() {
        match std::env::var_os("SystemRoot") {
            Some(root) => assert_eq!(
                explorer_path(),
                Some(PathBuf::from(root).join("explorer.exe"))
            ),
            None => assert_eq!(explorer_path(), None),
        }
    }

    #[test]
    fn 拖入路径按扩展名与目录归类() {
        assert_eq!(
            target_from_dropped(Path::new("C:\\Users\\a\\App.lnk"), false),
            Some(Target::Lnk {
                path: "C:\\Users\\a\\App.lnk".into(),
                display: Display::default(),
                resolved: None,
            })
        );
        assert!(matches!(
            target_from_dropped(Path::new("D:\\x\\工具.LNK"), false),
            Some(Target::Lnk { .. })
        ));
        assert!(matches!(
            target_from_dropped(Path::new("D:\\相册"), true),
            Some(Target::Folder { .. })
        ));
        assert!(matches!(
            target_from_dropped(Path::new("D:\\说明.txt"), false),
            Some(Target::File { .. })
        ));
        assert_eq!(target_from_dropped(Path::new(""), false), None);
        assert!(matches!(
            target_from_dropped(Path::new("D:\\a.b.c"), false),
            Some(Target::File { .. })
        ));
    }

    #[test]
    fn 系统工具分页内容就是设置里的勾选顺序() {
        let mut settings = Settings::default();
        let default_tools = enabled_tools(&settings);
        assert_eq!(default_tools.len(), 9);
        assert_eq!(default_tools[0], SystemTool::ThisPc);
        assert!(!default_tools.contains(&SystemTool::Hibernate));

        settings.set_tool_enabled(SystemTool::Hibernate, true);
        settings.set_tool_enabled(SystemTool::Run, true);
        assert_eq!(enabled_tools(&settings), settings.enabled_tools);
        assert_eq!(enabled_tools(&settings).last(), Some(&SystemTool::Run));
        for tool in SystemTool::ALL {
            settings.set_tool_enabled(tool, false);
        }
        assert!(enabled_tools(&settings).is_empty());
    }

    #[test]
    fn 系统工具条目界面_id_往返() {
        for tool in SystemTool::ALL {
            assert_eq!(system_tool_of(&system_entry_id(tool)), Some(tool));
        }
        assert_eq!(system_tool_of("system:不存在"), None);
        assert_eq!(system_tool_of("e-0001"), None);
        assert_eq!(system_tool_of(""), None);
    }

    #[test]
    fn 目标路径只对快捷方式与文件生效() {
        let mut layout = Layout::default();
        let ids = IdGenerator::with_seed(1);
        let tab = layout_ops::create_tab(&mut layout, &mut ids.clone());
        let lnk = Target::Lnk {
            path: "C:\\old.lnk".into(),
            display: Display::default(),
            resolved: None,
        };
        let entry =
            layout_ops::add_target_to_tab(&mut layout, &tab, &lnk, &mut ids.clone()).unwrap();
        let (target_id, _) = layout.targets.iter().next().unwrap();
        let target_id = target_id.clone();

        assert!(update_target_path(&mut layout, &target_id, "C:\\new.lnk"));
        assert!(matches!(
            layout.targets.get(&target_id),
            Some(Target::Lnk { path, .. }) if path == "C:\\new.lnk"
        ));
        assert!(!update_target_path(&mut layout, &target_id, "  "));
        assert!(!update_target_path(&mut layout, "t-none", "C:\\x"));

        let url = Target::Url {
            url: "https://a.dev".into(),
            display: Display::default(),
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &url, &mut ids.clone()).unwrap();
        let url_id = layout
            .targets
            .iter()
            .find(|(_, t)| matches!(t, Target::Url { .. }))
            .map(|(id, _)| id.clone())
            .unwrap();
        assert!(
            !update_target_path(&mut layout, &url_id, "C:\\x"),
            "网址没有路径可改"
        );
        let _ = entry;
    }

    #[test]
    fn 保存布局会同步面板项并可读回() {
        let dir = crate::crash::test_support::writable_test_dir("panel-persist");

        let mut layout = Layout::default();
        let mut ids = IdGenerator::with_seed(7);
        let tab = layout_ops::create_tab(&mut layout, &mut ids);
        let target = Target::Folder {
            path: "D:\\Docs".into(),
            display: Display::default(),
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids).unwrap();

        let settings = Settings {
            icon_size: 96,
            tab_bar: icondock_core::model::TabBarPos::Left,
            ..Default::default()
        };

        persist_layout(&mut layout, &settings, &dir).expect("保存布局");

        assert_eq!(layout.panel.icon_size, 96);
        assert_eq!(layout.panel.tab_bar, icondock_core::model::TabBarPos::Left);

        let outcome = storage::load_layout(&dir).expect("读布局");
        let reloaded = outcome.into_value();
        assert_eq!(reloaded.tabs.len(), 1);
        assert_eq!(reloaded.panel, layout.panel);
        assert_eq!(reloaded.targets, layout.targets);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 改快捷方式路径会清空解析快照() {
        let mut layout = Layout::default();
        let mut ids = IdGenerator::with_seed(1);
        let tab = layout_ops::create_tab(&mut layout, &mut ids);
        let lnk = Target::Lnk {
            path: "C:\\old.lnk".into(),
            display: Display::default(),
            resolved: Some(icondock_core::model::ResolvedShortcut {
                path: "C:\\old.exe".into(),
                args: Some("--old".into()),
                working_dir: None,
            }),
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &lnk, &mut ids).unwrap();
        let target_id = layout.targets.keys().next().unwrap().clone();

        assert!(update_target_path(&mut layout, &target_id, "C:\\old.lnk"));
        assert!(
            matches!(
                layout.targets.get(&target_id),
                Some(Target::Lnk {
                    resolved: Some(_),
                    ..
                })
            ),
            "路径没变时快照保留"
        );

        assert!(update_target_path(&mut layout, &target_id, "C:\\new.lnk"));
        assert!(
            matches!(
                layout.targets.get(&target_id),
                Some(Target::Lnk { path, resolved: None, .. }) if path == "C:\\new.lnk"
            ),
            "路径改了，旧快照必须清空等后台重新解析"
        );
    }
}
