//! 应用库规则：关键词过滤、失效判定，以及把扫描结果和布局合成界面用的列表。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::model::{normalize_path, Layout, ResolvedShortcut, Target};
use crate::platform::{LibrarySource, Platform, PlatformError, ScannedTarget};

/// 扫描到的条目名字里带这些词（不分大小写）就默认藏起来，免得卸载、说明文档混进添加列表。
pub const FILTER_KEYWORDS: [&str; 10] = [
    "卸载",
    "uninstall",
    "安装",
    "install",
    "setup",
    "帮助",
    "help",
    "readme",
    "许可证",
    "license",
];

pub fn matches_filter_rules(name: &str, enabled: bool) -> bool {
    if !enabled {
        return false;
    }
    let lower = name.to_lowercase();
    FILTER_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
}

/// 「添加」窗口的四类筛选；系统工具不在这里添加（由设置勾选生成），返回 `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryType {
    App,
    Folder,
    File,
    Url,
}

pub fn entry_type(target: &Target) -> Option<EntryType> {
    match target {
        Target::Lnk { .. } | Target::Appx { .. } => Some(EntryType::App),
        Target::Folder { .. } => Some(EntryType::Folder),
        Target::File { .. } => Some(EntryType::File),
        Target::Url { .. } => Some(EntryType::Url),
        Target::System { .. } => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LibraryItem {
    /// 布局里的目标 ID；刚扫描到、还没加入布局的目标还没有 ID。
    pub id: Option<String>,
    pub target: Target,
    /// 显示优先级：覆盖名 > 扫描名 > 目标默认名。
    pub name: String,
    pub source: Option<LibrarySource>,
    /// 命中关键词过滤（只对扫描来源生效，手动添加的不误伤）。
    pub filtered: bool,
    pub hidden: bool,
    pub in_tabs: bool,
    /// 失效只标灰显示，程序不自动删用户数据。
    pub invalid: bool,
}

pub struct LibraryInput<'a> {
    pub platform: &'a dyn Platform,
    pub layout: &'a Layout,
    pub scan: &'a [ScannedTarget],
    pub filter_enabled: bool,
}

/// 合并扫描结果和布局目标：先放扫描结果（保持扫描顺序），再补布局独有的目标（按 ID 排保证稳定）。
/// 逐个现场判失效要解析快捷方式，后台已经算好时改用 [`build_library_view_with`] 查表。
pub fn build_library_view(input: &LibraryInput) -> Vec<LibraryItem> {
    build_library_view_with(input, &|_| None)
}

/// `invalid` 返回 `Some` 就直接采信（让扫描线程在后台算好），返回 `None` 才在这里现场解析判定。
pub fn build_library_view_with(
    input: &LibraryInput<'_>,
    invalid: &dyn Fn(&Target) -> Option<bool>,
) -> Vec<LibraryItem> {
    // 按身份键合并目标；同一身份有多个 ID 时取排序后的第一个，保证每次结果一样
    let mut id_of_target: HashMap<String, &str> = HashMap::new();
    let targets_by_id: BTreeMap<&String, &Target> = input.layout.targets.iter().collect();
    for (id, target) in &targets_by_id {
        id_of_target
            .entry(target.identity_key())
            .or_insert(id.as_str());
    }
    let known_aumids = known_aumids(input.scan);

    let mut items = Vec::new();
    let mut seen_targets: HashSet<String> = HashSet::new();

    for scanned in input.scan {
        let key = scanned.target.identity_key();
        if !seen_targets.insert(key.clone()) {
            continue;
        }
        let id = id_of_target.get(&key).map(|id| (*id).to_owned());
        // 已入库的目标要带上用户改过的名字、图标等显示设置
        let mut view_target = scanned.target.clone();
        if let Some(layout_display) = id
            .as_deref()
            .and_then(|tid| input.layout.targets.get(tid))
            .and_then(Target::display)
        {
            if let Some(slot) = view_target.display_mut() {
                *slot = layout_display.clone();
            }
        }
        items.push(make_item(
            input.layout,
            id,
            &view_target,
            Some(scanned.name.as_str()),
            Some(scanned.source),
            input.filter_enabled,
            &known_aumids,
            input.platform,
            invalid(&scanned.target),
        ));
    }

    // 布局里独有的目标（手动加的文件、网址，或扫描已经扫不到的失效项）也放进列表
    for (id, target) in &targets_by_id {
        if !seen_targets.insert(target.identity_key()) {
            continue;
        }
        items.push(make_item(
            input.layout,
            Some((*id).to_owned()),
            target,
            None,
            None,
            input.filter_enabled,
            &known_aumids,
            input.platform,
            invalid(target),
        ));
    }
    items
}

#[allow(clippy::too_many_arguments)]
fn make_item(
    layout: &Layout,
    id: Option<String>,
    target: &Target,
    scanned_name: Option<&str>,
    source: Option<LibrarySource>,
    filter_enabled: bool,
    known_aumids: &HashSet<String>,
    platform: &dyn Platform,
    invalid: Option<bool>,
) -> LibraryItem {
    let name = target.display_name(scanned_name);
    let filtered = source.is_some() && matches_filter_rules(&name, filter_enabled);
    LibraryItem {
        hidden: id.as_deref().is_some_and(|id| layout.is_target_hidden(id)),
        in_tabs: id.as_deref().is_some_and(|id| layout.is_target_in_tabs(id)),
        id,
        name,
        filtered,
        target: target.clone(),
        source,
        invalid: invalid.unwrap_or_else(|| is_target_invalid(target, known_aumids, platform)),
    }
}

/// 本次扫描到的商店应用 AUMID（转小写），用来判断商店应用还在不在。
pub fn known_aumids(scan: &[ScannedTarget]) -> HashSet<String> {
    scan.iter()
        .filter_map(|scanned| match &scanned.target {
            Target::Appx { aumid, .. } => Some(aumid.trim().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// 失效判定：快捷方式或它的目标文件不在、商店应用不在本次扫描里、文件/文件夹路径不在。
/// 网址和系统工具永不失效；快捷方式目标为空（MSI 广告快捷方式）或解析报普通错误时也不算失效——宁可留着，别误删。
pub fn is_target_invalid(
    target: &Target,
    known_aumids: &HashSet<String>,
    platform: &dyn Platform,
) -> bool {
    match target {
        Target::Lnk { path, resolved, .. } => {
            let path = Path::new(path);
            if !path.exists() {
                // 快捷方式本体被删了，但之前存下的真实目标还在就还能用
                return match resolved {
                    Some(saved) => !Path::new(&saved.path).exists(),
                    None => true,
                };
            }
            match platform.shortcut_target(path) {
                Err(PlatformError::NotFound(_)) => true,
                Err(_) => false,
                Ok(None) => false,
                Ok(Some(destination)) => !destination.exists(),
            }
        }
        Target::Appx { aumid, .. } => !known_aumids.contains(aumid.trim().to_lowercase().as_str()),
        Target::File { path, .. } | Target::Folder { path, .. } => !Path::new(path).exists(),
        Target::Url { .. } | Target::System { .. } => false,
    }
}

/// 「打开所在位置」要定位的路径：快捷方式优先选真实目标，解析不到或目标已不存在才退回 `.lnk` 自己；商店应用、网址、系统工具没有磁盘路径返回 `None`。
pub fn location_to_reveal(target: &Target, platform: &dyn Platform) -> Option<PathBuf> {
    match target {
        Target::Lnk { path, resolved, .. } => {
            let path = Path::new(path);
            match platform.shortcut_target(path) {
                Ok(Some(destination)) if destination.exists() => Some(destination),
                _ => resolved
                    .as_ref()
                    .map(|saved| PathBuf::from(&saved.path))
                    .filter(|destination| destination.exists())
                    .or_else(|| Some(path.to_path_buf())),
            }
        }
        Target::File { path, .. } | Target::Folder { path, .. } => Some(PathBuf::from(path)),
        Target::Appx { .. } | Target::Url { .. } | Target::System { .. } => None,
    }
}

/// 收集存在但还没解析快照的快捷方式路径（去重），交给后台线程补解析。
pub fn missing_lnk_paths(layout: &Layout) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for target in layout.targets.values() {
        if let Target::Lnk {
            path,
            resolved: None,
            ..
        } = target
        {
            let candidate = Path::new(path);
            if candidate.exists() && seen.insert(normalize_path(path)) {
                out.push(candidate.to_path_buf());
            }
        }
    }
    out
}

/// 用扫描结果里同路径的快照补齐布局里缺快照的快捷方式，只填 `resolved` 不改用户显示设置。
pub fn merge_resolved_from_scan(layout: &mut Layout, scan: &[ScannedTarget]) -> bool {
    let mut by_path: HashMap<String, ResolvedShortcut> = HashMap::new();
    for scanned in scan {
        if let Target::Lnk {
            path,
            resolved: Some(saved),
            ..
        } = &scanned.target
        {
            by_path
                .entry(normalize_path(path))
                .or_insert_with(|| saved.clone());
        }
    }
    apply_resolved_map(layout, &by_path)
}

pub fn apply_resolved_patches(
    layout: &mut Layout,
    patches: &[(PathBuf, Option<ResolvedShortcut>)],
) -> bool {
    let mut by_path: HashMap<String, ResolvedShortcut> = HashMap::new();
    for (path, resolved) in patches {
        if let Some(saved) = resolved {
            by_path
                .entry(normalize_path(&path.to_string_lossy()))
                .or_insert_with(|| saved.clone());
        }
    }
    apply_resolved_map(layout, &by_path)
}

fn apply_resolved_map(layout: &mut Layout, by_path: &HashMap<String, ResolvedShortcut>) -> bool {
    if by_path.is_empty() {
        return false;
    }
    let mut changed = false;
    for target in layout.targets.values_mut() {
        if let Target::Lnk { path, resolved, .. } = target {
            if resolved.is_none() {
                if let Some(saved) = by_path.get(&normalize_path(path)) {
                    *resolved = Some(saved.clone());
                    changed = true;
                }
            }
        }
    }
    changed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeFilter {
    #[default]
    All,
    App,
    Folder,
    File,
    Url,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryQuery {
    pub type_filter: TypeFilter,
    pub only_not_in_tabs: bool,
    pub include_hidden: bool,
    pub include_filtered: bool,
    /// 默认不显示失效项，只有「重新定位」流程会打开。
    pub include_invalid: bool,
}

pub fn filter_items<'a>(items: &'a [LibraryItem], query: &LibraryQuery) -> Vec<&'a LibraryItem> {
    items
        .iter()
        .filter(|item| {
            if item.hidden && !query.include_hidden {
                return false;
            }
            if item.filtered && !query.include_filtered {
                return false;
            }
            if item.invalid && !query.include_invalid {
                return false;
            }
            if query.only_not_in_tabs && item.in_tabs {
                return false;
            }
            if query.type_filter != TypeFilter::All {
                match (entry_type(&item.target), query.type_filter) {
                    (Some(EntryType::App), TypeFilter::App)
                    | (Some(EntryType::Folder), TypeFilter::Folder)
                    | (Some(EntryType::File), TypeFilter::File)
                    | (Some(EntryType::Url), TypeFilter::Url) => {}
                    _ => return false,
                }
            }
            true
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};
    use crate::model::{Display, SystemTool};
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn lnk(path: &str) -> Target {
        Target::Lnk {
            path: path.to_owned(),
            display: Display::default(),
            resolved: None,
        }
    }

    fn scanned(target: Target, name: &str, source: LibrarySource) -> ScannedTarget {
        ScannedTarget {
            target,
            name: name.to_owned(),
            source,
        }
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"").expect("创建文件不应失败");
        path
    }

    fn view(platform: &dyn Platform, layout: &Layout, scan: &[ScannedTarget]) -> Vec<LibraryItem> {
        build_library_view(&LibraryInput {
            platform,
            layout,
            scan,
            filter_enabled: true,
        })
    }

    #[test]
    fn every_filter_keyword_matches_case_insensitively() {
        let sample = "某程序 卸载工具";
        assert!(matches_filter_rules(sample, true));
        assert!(matches_filter_rules("App UNINSTALL.exe", true));
        assert!(matches_filter_rules("安装向导", true));
        assert!(matches_filter_rules("Setup Guide", true));
        assert!(matches_filter_rules("在线INSTALL", true));
        assert!(matches_filter_rules("使用HELP.chm", true));
        assert!(matches_filter_rules("README!", true));
        assert!(matches_filter_rules("LICENSE.txt", true));
        assert!(matches_filter_rules("许可证信息", true));
        for keyword in FILTER_KEYWORDS {
            let name = format!("某某{keyword}某某");
            assert!(
                matches_filter_rules(&name, true),
                "关键词 {keyword} 应该能命中"
            );
        }
    }

    #[test]
    fn filter_rules_can_be_disabled_and_non_matching_pass() {
        assert!(!matches_filter_rules("正常程序", true));
        assert!(!matches_filter_rules("卸载器", false), "规则关闭时不过滤");
        assert!(!matches_filter_rules("任何名字", false));
    }

    #[test]
    fn invalid_rules_for_shortcuts() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        for name in ["ok.lnk", "dead.lnk", "empty.lnk"] {
            touch(dir.path(), name);
        }
        touch(dir.path(), "target.exe");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([
                (
                    dir.path().join("ok.lnk"),
                    Some(dir.path().join("target.exe")),
                ),
                (
                    dir.path().join("dead.lnk"),
                    Some(PathBuf::from("C:\\nowhere\\gone.exe")),
                ),
                (dir.path().join("empty.lnk"), None),
            ]),
            ..Default::default()
        });
        let empty = HashSet::new();

        assert!(is_target_invalid(
            &lnk("C:\\missing.lnk"),
            &empty,
            &platform
        ));
        let ok = lnk(dir.path().join("ok.lnk").to_str().expect("路径可显示"));
        assert!(!is_target_invalid(&ok, &empty, &platform));
        let dead = lnk(dir.path().join("dead.lnk").to_str().expect("路径可显示"));
        assert!(is_target_invalid(&dead, &empty, &platform));
        let empty_target = lnk(dir.path().join("empty.lnk").to_str().expect("路径可显示"));
        assert!(!is_target_invalid(&empty_target, &empty, &platform));
        let unconfigured = lnk(dir
            .path()
            .join("unconfigured.lnk")
            .to_str()
            .expect("路径可显示"));
        touch(dir.path(), "unconfigured.lnk");
        assert!(is_target_invalid(&unconfigured, &empty, &platform));
    }

    #[test]
    fn missing_shortcut_file_is_invalid_without_asking_the_platform() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let platform = FakePlatform::new(FakeState::default());
        assert!(is_target_invalid(
            &lnk(dir.path().join("不存在.lnk").to_str().expect("路径可显示")),
            &HashSet::new(),
            &platform
        ));
    }

    #[test]
    fn invalid_rules_for_files_folders_and_appx() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let platform = FakePlatform::new(FakeState::default());
        let empty = HashSet::new();

        let existing = touch(dir.path(), "文档.txt");
        let file_ok = Target::File {
            path: existing.to_str().expect("路径可显示").to_owned(),
            display: Display::default(),
        };
        assert!(!is_target_invalid(&file_ok, &empty, &platform));

        let file_dead = Target::File {
            path: "C:\\nowhere\\文档.txt".to_owned(),
            display: Display::default(),
        };
        assert!(is_target_invalid(&file_dead, &empty, &platform));

        let folder_ok = Target::Folder {
            path: dir.path().to_str().expect("路径可显示").to_owned(),
            display: Display::default(),
        };
        assert!(!is_target_invalid(&folder_ok, &empty, &platform));

        let folder_dead = Target::Folder {
            path: "C:\\nowhere\\目录".to_owned(),
            display: Display::default(),
        };
        assert!(is_target_invalid(&folder_dead, &empty, &platform));

        let aumid = "Vendor.App_8wekyb3d8bbwe!App";
        let known = HashSet::from([aumid.to_lowercase()]);
        let appx = Target::Appx {
            aumid: aumid.to_owned(),
            display: Display::default(),
        };
        assert!(!is_target_invalid(&appx, &known, &platform));
        assert!(is_target_invalid(&appx, &empty, &platform));

        let url = Target::Url {
            url: "https://example.com".to_owned(),
            display: Display::default(),
        };
        let system = Target::System {
            tool: SystemTool::Lock,
        };
        assert!(!is_target_invalid(&url, &empty, &platform));
        assert!(!is_target_invalid(&system, &empty, &platform));
    }

    #[test]
    fn location_to_reveal_shortcut_target_and_fallback_cases() {
        enum MapCase {
            ResolvedTarget,
            MissingTarget,
            Unconfigured,
            EmptyTarget,
        }
        for (name, case) in [
            ("目标存在返回目标", MapCase::ResolvedTarget),
            ("目标不存在退回 lnk", MapCase::MissingTarget),
            ("解析报错退回 lnk", MapCase::Unconfigured),
            ("目标为空退回 lnk", MapCase::EmptyTarget),
        ] {
            let dir = tempfile::tempdir().expect("临时目录不应失败");
            let shortcut_path = dir.path().join("微信.lnk");
            let mapping: Option<Option<PathBuf>> = match case {
                MapCase::ResolvedTarget => Some(Some(touch(dir.path(), "app.exe"))),
                MapCase::MissingTarget => Some(Some(PathBuf::from(r"C:\nowhere\gone.exe"))),
                MapCase::Unconfigured => None,
                MapCase::EmptyTarget => Some(None),
            };
            let shortcut_targets: HashMap<PathBuf, Option<PathBuf>> = match mapping {
                Some(v) => HashMap::from([(shortcut_path.clone(), v)]),
                None => HashMap::new(),
            };
            let platform = FakePlatform::new(FakeState {
                shortcut_targets,
                ..Default::default()
            });
            let shortcut = lnk(shortcut_path.to_str().expect("路径可显示"));
            let expected = match case {
                MapCase::ResolvedTarget => Some(dir.path().join("app.exe")),
                _ => Some(shortcut_path.clone()),
            };
            assert_eq!(location_to_reveal(&shortcut, &platform), expected, "{name}");
        }
    }

    #[test]
    fn location_to_reveal_returns_self_for_files_and_folders() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let platform = FakePlatform::new(FakeState::default());

        let existing = touch(dir.path(), "说明.pdf");
        let file = Target::File {
            path: existing.to_str().expect("路径可显示").to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            location_to_reveal(&file, &platform),
            Some(existing.clone()),
            "文件返回自身路径"
        );

        let folder = Target::Folder {
            path: dir.path().to_str().expect("路径可显示").to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            location_to_reveal(&folder, &platform),
            Some(dir.path().to_path_buf()),
            "文件夹返回自身路径"
        );
    }

    #[test]
    fn location_to_reveal_is_none_for_appx_url_and_system() {
        let platform = FakePlatform::new(FakeState::default());
        let appx = Target::Appx {
            aumid: "Vendor.App_8wekyb3d8bbwe!App".to_owned(),
            display: Display::default(),
        };
        let url = Target::Url {
            url: "https://example.com".to_owned(),
            display: Display::default(),
        };
        let system = Target::System {
            tool: SystemTool::Lock,
        };
        assert_eq!(
            location_to_reveal(&appx, &platform),
            None,
            "商店应用没有磁盘路径"
        );
        assert_eq!(
            location_to_reveal(&url, &platform),
            None,
            "网址没有本地路径"
        );
        assert_eq!(
            location_to_reveal(&system, &platform),
            None,
            "系统工具没有磁盘路径"
        );
    }

    #[test]
    fn known_aumids_are_collected_lowercased() {
        let scan = vec![
            scanned(
                Target::Appx {
                    aumid: "A.B!C".to_owned(),
                    display: Display::default(),
                },
                "c",
                LibrarySource::AppsFolder,
            ),
            scanned(lnk("C:\\a.lnk"), "a", LibrarySource::UserStartMenu),
        ];
        let known = known_aumids(&scan);
        assert_eq!(known, HashSet::from(["a.b!c".to_owned()]));
    }

    #[test]
    fn view_merges_scan_and_layout_and_dedupes() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let lnk_path = touch(dir.path(), "app.lnk");
        let target = lnk(lnk_path.to_str().expect("路径可显示"));

        let mut layout = Layout::default();
        layout.targets.insert("t-1".to_owned(), target.clone());
        layout.tabs.push(crate::model::Tab {
            id: "tab-1".to_owned(),
            name: "常用".to_owned(),
            entries: vec!["e-1".to_owned()],
        });
        layout.entries.insert(
            "e-1".to_owned(),
            crate::model::Entry {
                target: "t-1".to_owned(),
            },
        );

        let scan = vec![
            scanned(target.clone(), "应用", LibrarySource::UserStartMenu),
            scanned(target.clone(), "应用", LibrarySource::CommonStartMenu),
            scanned(
                Target::Appx {
                    aumid: "X.Y!Z".to_owned(),
                    display: Display::default(),
                },
                "商店应用",
                LibrarySource::AppsFolder,
            ),
        ];
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([(lnk_path.clone(), Some(dir.path().join("app.exe")))]),
            ..Default::default()
        });
        touch(dir.path(), "app.exe");

        let items = view(&platform, &layout, &scan);
        assert_eq!(items.len(), 2, "扫描去重后两条");

        let first = &items[0];
        assert_eq!(first.id.as_deref(), Some("t-1"));
        assert_eq!(first.name, "应用");
        assert_eq!(first.source, Some(LibrarySource::UserStartMenu));
        assert!(!first.filtered);
        assert!(!first.hidden);
        assert!(first.in_tabs, "已在分页里");
        assert!(!first.invalid);

        let second = &items[1];
        assert_eq!(second.id, None, "还没入库的目标没有 ID");
        assert_eq!(second.name, "商店应用");
        assert!(second.source.is_some());
        assert!(!second.in_tabs);
    }

    #[test]
    fn view_includes_layout_only_targets_with_flags() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let file_path = touch(dir.path(), "手动文件.txt");
        let other_path = touch(dir.path(), "另一个手动文件.txt");
        let file_target = Target::File {
            path: file_path.to_str().expect("路径可显示").to_owned(),
            display: Display {
                name: Some("我的笔记".to_owned()),
                ..Display::default()
            },
        };
        let mut layout = Layout::default();
        layout.targets.insert("t-file".to_owned(), file_target);
        layout.targets.insert(
            "t-dead".to_owned(),
            Target::Appx {
                aumid: "Gone.App_8wekyb3d8bbwe!App".to_owned(),
                display: Display::default(),
            },
        );
        // 手动加的文件就算名字带「卸载」也不能被关键词规则藏掉
        layout.targets.insert(
            "t-uninstall".to_owned(),
            Target::File {
                path: other_path.to_str().expect("路径可显示").to_owned(),
                display: Display {
                    name: Some("卸载工具".to_owned()),
                    ..Display::default()
                },
            },
        );
        layout.hidden_targets.push("t-dead".to_owned());

        let items = view(&FakePlatform::new(FakeState::default()), &layout, &[]);
        assert_eq!(items.len(), 3);

        let file = items
            .iter()
            .find(|i| i.id.as_deref() == Some("t-file"))
            .expect("应有 t-file");
        assert_eq!(file.name, "我的笔记", "显示覆盖优先于默认名");
        assert!(file.source.is_none());
        assert!(!file.filtered, "布局独有的目标不受过滤规则影响");
        assert!(!file.invalid);

        let dead = items
            .iter()
            .find(|i| i.id.as_deref() == Some("t-dead"))
            .expect("应有 t-dead");
        assert!(dead.hidden);
        assert!(dead.invalid, "不在扫描里的商店应用判失效");
        assert_eq!(dead.name, "App", "没有扫描名时用目标默认名");

        let keyword = items
            .iter()
            .find(|i| i.id.as_deref() == Some("t-uninstall"))
            .expect("应有该条");
        assert!(!keyword.filtered);
    }

    #[test]
    fn view_marks_filtered_by_scan_names() {
        let scan = vec![
            scanned(
                lnk("C:\\a.lnk"),
                "程序 卸载器",
                LibrarySource::UserStartMenu,
            ),
            scanned(
                lnk("C:\\b.lnk"),
                "Setup Wizard",
                LibrarySource::CommonStartMenu,
            ),
            scanned(lnk("C:\\c.lnk"), "正常应用", LibrarySource::UserStartMenu),
        ];
        let layout = Layout::default();
        let platform = FakePlatform::new(FakeState::default());

        let mut input = LibraryInput {
            platform: &platform,
            layout: &layout,
            scan: &scan,
            filter_enabled: true,
        };
        let items = build_library_view(&input);
        assert!(items[0].filtered);
        assert!(items[1].filtered, "不区分大小写");
        assert!(!items[2].filtered);

        input.filter_enabled = false;
        let items = build_library_view(&input);
        assert!(!items[0].filtered, "规则关闭时不过滤");
    }

    #[test]
    fn empty_inputs_produce_empty_view() {
        let layout = Layout::default();
        let platform = FakePlatform::new(FakeState::default());
        let items = view(&platform, &layout, &[]);
        assert!(items.is_empty());
    }

    #[test]
    fn entry_type_mapping() {
        for (target, expected) in [
            (lnk(r"C:\a.lnk"), Some(EntryType::App)),
            (
                Target::Appx {
                    aumid: "a!b".to_owned(),
                    display: Display::default(),
                },
                Some(EntryType::App),
            ),
            (
                Target::Folder {
                    path: "C:\\".to_owned(),
                    display: Display::default(),
                },
                Some(EntryType::Folder),
            ),
            (
                Target::File {
                    path: r"C:\a.txt".to_owned(),
                    display: Display::default(),
                },
                Some(EntryType::File),
            ),
            (
                Target::Url {
                    url: "https://a.com".to_owned(),
                    display: Display::default(),
                },
                Some(EntryType::Url),
            ),
            (
                Target::System {
                    tool: SystemTool::Lock,
                },
                None,
            ),
        ] {
            assert_eq!(entry_type(&target), expected, "{target:?}");
        }
    }

    fn sample_items() -> Vec<LibraryItem> {
        vec![
            LibraryItem {
                id: Some("t-1".to_owned()),
                target: lnk("C:\\a.lnk"),
                name: "应用A".to_owned(),
                source: Some(LibrarySource::UserStartMenu),
                filtered: false,
                hidden: false,
                in_tabs: true,
                invalid: false,
            },
            LibraryItem {
                id: Some("t-2".to_owned()),
                target: Target::Folder {
                    path: "C:\\dir".to_owned(),
                    display: Display::default(),
                },
                name: "目录".to_owned(),
                source: None,
                filtered: false,
                hidden: false,
                in_tabs: false,
                invalid: false,
            },
            LibraryItem {
                id: Some("t-3".to_owned()),
                target: Target::File {
                    path: "C:\\卸载.txt".to_owned(),
                    display: Display::default(),
                },
                name: "卸载说明".to_owned(),
                source: Some(LibrarySource::UserStartMenu),
                filtered: true,
                hidden: false,
                in_tabs: false,
                invalid: false,
            },
            LibraryItem {
                id: Some("t-4".to_owned()),
                target: Target::Url {
                    url: "https://example.com".to_owned(),
                    display: Display::default(),
                },
                name: "网址".to_owned(),
                source: None,
                filtered: false,
                hidden: true,
                in_tabs: false,
                invalid: false,
            },
            LibraryItem {
                id: Some("t-5".to_owned()),
                target: Target::Appx {
                    aumid: "x!y".to_owned(),
                    display: Display::default(),
                },
                name: "失效应用".to_owned(),
                source: None,
                filtered: false,
                hidden: false,
                in_tabs: false,
                invalid: true,
            },
            LibraryItem {
                id: Some("t-6".to_owned()),
                target: Target::System {
                    tool: SystemTool::Lock,
                },
                name: "锁定".to_owned(),
                source: None,
                filtered: false,
                hidden: false,
                in_tabs: false,
                invalid: false,
            },
        ]
    }

    #[test]
    fn default_query_keeps_visible_items_only() {
        let items = sample_items();
        let shown = filter_items(&items, &LibraryQuery::default());
        let ids: Vec<Option<&str>> = shown.iter().map(|i| i.id.as_deref()).collect();
        assert_eq!(ids, vec![Some("t-1"), Some("t-2"), Some("t-6")]);
    }

    #[test]
    fn include_flags_relax_each_hiding_reason() {
        let items = sample_items();
        let ids_for = |query: LibraryQuery| -> Vec<&str> {
            filter_items(&items, &query)
                .iter()
                .map(|i| i.id.as_deref().expect("测试数据都有 id"))
                .collect()
        };
        let hidden = ids_for(LibraryQuery {
            include_hidden: true,
            ..LibraryQuery::default()
        });
        assert!(hidden.contains(&"t-4"));
        assert!(!hidden.contains(&"t-3"));

        let filtered = ids_for(LibraryQuery {
            include_filtered: true,
            ..LibraryQuery::default()
        });
        assert!(filtered.contains(&"t-3"));

        let invalid = ids_for(LibraryQuery {
            include_invalid: true,
            ..LibraryQuery::default()
        });
        assert!(invalid.contains(&"t-5"));
    }

    #[test]
    fn type_filters_select_each_category() {
        let items = sample_items();

        for (filter, expected) in [
            (TypeFilter::App, vec!["t-1"]),
            (TypeFilter::Folder, vec!["t-2"]),
            (TypeFilter::Url, vec!["t-4"]),
        ] {
            let query = LibraryQuery {
                type_filter: filter,
                include_hidden: true,
                ..LibraryQuery::default()
            };
            let ids: Vec<&str> = filter_items(&items, &query)
                .iter()
                .map(|i| i.id.as_deref().expect("测试数据都有 id"))
                .collect();
            assert_eq!(ids, expected, "筛选 {filter:?}");
        }

        let query = LibraryQuery {
            type_filter: TypeFilter::File,
            ..LibraryQuery::default()
        };
        assert!(
            filter_items(&items, &query).is_empty(),
            "系统工具不进任何类"
        );

        let query = LibraryQuery {
            type_filter: TypeFilter::App,
            include_hidden: true,
            ..LibraryQuery::default()
        };
        assert!(
            !filter_items(&items, &query)
                .iter()
                .any(|i| i.id.as_deref() == Some("t-6")),
            "系统工具不出现在应用类里"
        );
    }

    #[test]
    fn only_not_in_tabs_excludes_pinned() {
        let items = sample_items();
        let query = LibraryQuery {
            only_not_in_tabs: true,
            ..LibraryQuery::default()
        };
        let ids: Vec<&str> = filter_items(&items, &query)
            .iter()
            .map(|i| i.id.as_deref().expect("测试数据都有 id"))
            .collect();
        assert_eq!(ids, vec!["t-2", "t-6"]);
    }
}

#[cfg(test)]
mod resolved_shortcut_tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};
    use crate::layout_ops;
    use crate::model::{Display, IdGenerator, Layout, ResolvedShortcut, Target};
    use crate::platform::ScannedTarget;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("icondock-resolved-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn saved(path: &str) -> ResolvedShortcut {
        ResolvedShortcut {
            path: path.to_owned(),
            args: None,
            working_dir: None,
        }
    }

    fn lnk_snap(path: &Path, resolved: Option<ResolvedShortcut>) -> Target {
        Target::Lnk {
            path: path.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved,
        }
    }

    #[test]
    fn deleted_shortcut_with_saved_target_is_valid() {
        let dir = temp_dir("valid");
        let app = dir.join("app.exe");
        fs::write(&app, b"").unwrap();
        let dead_lnk = dir.join("桌面图标.lnk");
        let platform = FakePlatform::new(FakeState::default());
        let target = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(&app.to_string_lossy())),
        };
        assert!(
            !is_target_invalid(&target, &HashSet::new(), &platform),
            "快捷方式被删但保存的目标还在，应判有效"
        );

        let gone = lnk_snap(&dead_lnk, Some(saved(r"C:\nowhere\gone.exe")));
        assert!(
            is_target_invalid(&gone, &HashSet::new(), &platform),
            "保存的目标也不在时应判失效"
        );

        let no_snapshot = lnk_snap(&dead_lnk, None);
        assert!(
            is_target_invalid(&no_snapshot, &HashSet::new(), &platform),
            "没有快照的已删快捷方式应判失效"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn location_to_reveal_uses_saved_target_when_lnk_missing() {
        let dir = temp_dir("reveal");
        let app = dir.join("app.exe");
        fs::write(&app, b"").unwrap();
        let dead_lnk = dir.join("桌面图标.lnk");
        let platform = FakePlatform::new(FakeState::default());
        let target = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(&app.to_string_lossy())),
        };
        assert_eq!(location_to_reveal(&target, &platform), Some(app.clone()));
        let gone = lnk_snap(&dead_lnk, Some(saved(r"C:\nowhere\gone.exe")));
        assert_eq!(
            location_to_reveal(&gone, &platform),
            Some(dead_lnk.clone()),
            "快照目标不存在时退回快捷方式自身"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merge_resolved_from_scan_fills_missing_snapshot_only() {
        let mut layout = Layout::default();
        let mut ids = IdGenerator::new();
        let tab = layout_ops::create_tab(&mut layout, &mut ids);
        let display = Display {
            name: Some("我的微信".to_owned()),
            ..Display::default()
        };
        let target = Target::Lnk {
            path: r"C:\Users\a\Desktop\微信.lnk".to_owned(),
            display: display.clone(),
            resolved: None,
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids).unwrap();
        let scan = vec![ScannedTarget {
            target: Target::Lnk {
                path: r"c:/users/a/desktop/微信.lnk".to_owned(),
                display: Display::default(),
                resolved: Some(saved(r"C:\Program Files\WeChat\WeChat.exe")),
            },
            name: "微信".to_owned(),
            source: LibrarySource::Desktop,
        }];
        assert!(
            merge_resolved_from_scan(&mut layout, &scan),
            "同路径的旧快捷方式应当被补全"
        );
        let updated = layout.targets.values().next().unwrap();
        match updated {
            Target::Lnk {
                display: d,
                resolved,
                ..
            } => {
                assert_eq!(d, &display, "补全不能改显示设置");
                assert_eq!(
                    resolved,
                    &Some(saved(r"C:\Program Files\WeChat\WeChat.exe"))
                );
            }
            other => panic!("应当是快捷方式：{other:?}"),
        }
        assert!(
            !merge_resolved_from_scan(&mut layout, &scan),
            "已经补全过不应重复改动"
        );
    }

    #[test]
    fn apply_resolved_patches_matches_case_and_slash_insensitively() {
        let mut layout = Layout::default();
        let mut ids = IdGenerator::new();
        let tab = layout_ops::create_tab(&mut layout, &mut ids);
        let target = Target::Lnk {
            path: r"C:\Apps\Tool.lnk".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids).unwrap();
        let patches = vec![(
            PathBuf::from(r"c:/apps/tool.lnk"),
            Some(saved(r"C:\Apps\Tool.exe")),
        )];
        assert!(apply_resolved_patches(&mut layout, &patches));
        assert!(matches!(
            layout.targets.values().next().unwrap(),
            Target::Lnk { resolved: Some(saved), .. } if saved.path == r"C:\Apps\Tool.exe"
        ));
        assert!(!apply_resolved_patches(&mut layout, &patches));
    }

    #[test]
    fn missing_lnk_paths_collects_only_existing_unresolved_shortcuts() {
        let dir = temp_dir("missing");
        let present = dir.join("present.lnk");
        let resolved_lnk = dir.join("resolved.lnk");
        fs::write(&present, b"").unwrap();
        fs::write(&resolved_lnk, b"").unwrap();
        let mut layout = Layout::default();
        layout
            .targets
            .insert("t-1".to_owned(), lnk_snap(&present, None));
        layout.targets.insert(
            "t-2".to_owned(),
            Target::Lnk {
                path: present.to_string_lossy().into_owned(),
                display: Display {
                    name: Some("另一个名字".to_owned()),
                    ..Display::default()
                },
                resolved: None,
            },
        );
        layout.targets.insert(
            "t-3".to_owned(),
            lnk_snap(&resolved_lnk, Some(saved(r"C:\Apps\Other.exe"))),
        );
        layout
            .targets
            .insert("t-4".to_owned(), lnk_snap(&dir.join("absent.lnk"), None));
        let paths = missing_lnk_paths(&layout);
        assert_eq!(
            paths,
            vec![present.clone()],
            "只收集存在且缺快照的快捷方式路径，同路径去重"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
