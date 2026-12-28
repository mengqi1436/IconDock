//! 应用库规则：过滤、失效判定、视图构建与筛选（`docs/DESIGN.md` 6.3 与 4.4）。
//!
//! 输入是最近一次扫描结果（来自 [`Platform::scan_library`]）和当前布局，
//! 输出"应用库视图"。视图是纯数据：界面层拿它渲染"添加"窗口和搜索列表。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::model::{normalize_path, Layout, ResolvedShortcut, Target};
use crate::platform::{LibrarySource, Platform, PlatformError, ScannedTarget};

/// 过滤关键词。名称含其中之一（不区分大小写的子串）就不在应用库里显示。
/// 规则来自 6.3，`install` 与 `setup` 是对抗审查 A4 补上的。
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

/// 一个名称是否命中过滤规则。`enabled` 为 false 时规则关闭，一律不过滤。
pub fn matches_filter_rules(name: &str, enabled: bool) -> bool {
    if !enabled {
        return false;
    }
    let lower = name.to_lowercase();
    FILTER_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
}

/// 一个条目属于"添加"窗口四类筛选中的哪一类。
/// 系统工具不属于任何一类（它的分页由设置勾选生成，不从应用库添加）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryType {
    App,
    Folder,
    File,
    Url,
}

/// 目标归入哪一类筛选。
pub fn entry_type(target: &Target) -> Option<EntryType> {
    match target {
        Target::Lnk { .. } | Target::Appx { .. } => Some(EntryType::App),
        Target::Folder { .. } => Some(EntryType::Folder),
        Target::File { .. } => Some(EntryType::File),
        Target::Url { .. } => Some(EntryType::Url),
        Target::System { .. } => None,
    }
}

/// 应用库视图里的一条。
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryItem {
    /// 目标在布局里的 ID。扫描到但还没加入布局的目标没有 ID，加入时才分配。
    pub id: Option<String>,
    pub target: Target,
    /// 显示名：用户的显示覆盖优先，其次扫描名，最后目标自带的默认名。
    pub name: String,
    /// 来源。布局里独有的目标（手动添加的文件、导入后失效的目标）没有来源。
    pub source: Option<LibrarySource>,
    /// 名称命中过滤规则。只对扫描来源的条目做过滤，用户手动添加的不误伤。
    pub filtered: bool,
    /// 在应用库里被手动隐藏。
    pub hidden: bool,
    /// 已加入任何分页。
    pub in_tabs: bool,
    /// 已失效（判定规则见 [`is_target_invalid`]）。程序不会自动删除，只显示灰色。
    pub invalid: bool,
}

/// 构建视图需要的全部输入。
pub struct LibraryInput<'a> {
    pub platform: &'a dyn Platform,
    pub layout: &'a Layout,
    /// 最近一次扫描的结果。为空时视图只剩布局里已有的目标。
    pub scan: &'a [ScannedTarget],
    /// 过滤规则是否启用（来自设置）。
    pub filter_enabled: bool,
}

/// 构建应用库视图：扫描结果与布局里的目标合并、去重，并算出各标志位。
///
/// 顺序：先扫描结果（按扫描顺序），再布局里独有的目标（按 ID 排序），保持稳定。
///
/// 失效判定对每个目标逐条现算（[`is_target_invalid`]，快捷方式要解析目标）。
/// 扫描线程已经把判定表算好时，改走 [`build_library_view_with`] 免去解析。
pub fn build_library_view(input: &LibraryInput) -> Vec<LibraryItem> {
    build_library_view_with(input, &|_| None)
}

/// [`build_library_view`] 的查表变体：`invalid` 对某目标返回 `Some(是否失效)` 时
/// 直接采信，返回 `None` 才现场判定（[`is_target_invalid`]）。
///
/// 两条路径的语义：生产里扫描线程对每个扫描条目算好判定随结果带回（快捷方式
/// 解析都在后台线程），主线程重建视图时对扫描来源的目标查表；表里没有的目标
/// （布局独有的手动条目等）仍现算。测试与工具可以用任意闭包替代表。
pub fn build_library_view_with(
    input: &LibraryInput<'_>,
    invalid: &dyn Fn(&Target) -> Option<bool>,
) -> Vec<LibraryItem> {
    // 布局里的目标 ID。同一个 target 理论上只该有一个 ID，但导入可能带来重复；
    // 按 ID 排序后取先遇到的，保证结果稳定。
    let mut id_of_target: HashMap<&Target, &str> = HashMap::new();
    let targets_by_id: BTreeMap<&String, &Target> = input.layout.targets.iter().collect();
    for (id, target) in &targets_by_id {
        id_of_target.entry(target).or_insert(id.as_str());
    }
    let known_aumids = known_aumids(input.scan);

    let mut items = Vec::new();
    let mut seen_targets: HashSet<&Target> = HashSet::new();

    // 扫描来源的条目
    for scanned in input.scan {
        if !seen_targets.insert(&scanned.target) {
            // 同一个目标出现多次（用户级与系统级目录指向同一文件）只留一条
            continue;
        }
        let id = id_of_target.get(&scanned.target).map(|id| (*id).to_owned());
        items.push(make_item(
            input.layout,
            id,
            &scanned.target,
            Some(scanned.name.as_str()),
            Some(scanned.source),
            input.filter_enabled,
            &known_aumids,
            input.platform,
            invalid(&scanned.target),
        ));
    }

    // 布局里独有的目标：手动添加的文件、文件夹、网址，以及失效后扫描不再返回的
    for (id, target) in &targets_by_id {
        if seen_targets.contains(target) {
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

/// 最近一次扫描里所有商店应用的 AUMID（统一小写）。失效判定用。
pub fn known_aumids(scan: &[ScannedTarget]) -> HashSet<String> {
    scan.iter()
        .filter_map(|scanned| match &scanned.target {
            Target::Appx { aumid, .. } => Some(aumid.trim().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// 判定一个目标是否失效。规则来自 6.3：
///
/// | 类型 | 判定 |
/// |---|---|
/// | 快捷方式 | `.lnk` 文件不存在，或解析出的目标非空且文件不存在 |
/// | 商店应用 | AUMID 不在最近一次扫描结果里 |
/// | 文件、文件夹 | 路径不存在 |
/// | 网址、系统工具 | 不判失效 |
///
/// 解析快捷方式时的 `Ok(None)` 表示目标为空（MSI 广告快捷方式），不算失效；
/// 除"文件不存在"（[`PlatformError::NotFound`]）之外的解析错误按正常处理，
/// 宁可显示一个点了会失败的条目，也不误删。
pub fn is_target_invalid(
    target: &Target,
    known_aumids: &HashSet<String>,
    platform: &dyn Platform,
) -> bool {
    match target {
        Target::Lnk { path, resolved, .. } => {
            let path = Path::new(path);
            if !path.exists() {
                // 桌面快捷方式被删后，只要保存过解析出的真实目标且它还在，就仍可用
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

/// "打开所在位置"要在资源管理器里选中的路径。
///
/// 快捷方式穿透到解析出的目标（定位到应用本体而不是 `.lnk` 自己）；
/// 解析失败、目标为空、目标不存在时退回快捷方式自己。文件与文件夹就是自身。
/// 商店应用、网址、系统工具没有磁盘路径，返回 `None`。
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

/// 布局里还没有解析快照、且 `.lnk` 文件仍在的快捷方式路径（去重）。
/// 后台补全线程拿它逐条解析。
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

/// 用扫描结果里同路径快捷方式的解析快照，补全布局里还没有快照的快捷方式。
/// 只填 `resolved`，不动用户的显示设置；返回是否有改动。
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

/// 把后台补全得到的解析快照写回布局（按路径匹配，只补 `resolved` 为空的快捷方式）。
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

/// "添加"窗口的类型筛选。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeFilter {
    #[default]
    All,
    App,
    Folder,
    File,
    Url,
}

/// 应用库视图的筛选条件，对应"添加"窗口的控件。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryQuery {
    pub type_filter: TypeFilter,
    /// "仅看未加入任何分页"
    pub only_not_in_tabs: bool,
    /// 是否显示手动隐藏的条目（默认不显示）
    pub include_hidden: bool,
    /// 是否显示命中过滤规则的条目（默认不显示）
    pub include_filtered: bool,
    /// 是否显示失效的条目（默认不显示；重新定位流程需要打开）
    pub include_invalid: bool,
}

/// 按条件筛出视图里的条目（借用，不改变顺序）。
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

    /// 在临时目录里造一个真实存在的文件，返回它的路径。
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
        // 十个关键词里上面已覆盖 9 个，补上"帮助"对应的英文之外的其余检查：
        // 逐个关键词确认都能命中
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
        // 三个真实存在的 .lnk 文件，解析结果各不相同
        for name in ["ok.lnk", "dead.lnk", "empty.lnk"] {
            touch(dir.path(), name);
        }
        touch(dir.path(), "target.exe");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([
                // 存在且目标存在
                (
                    dir.path().join("ok.lnk"),
                    Some(dir.path().join("target.exe")),
                ),
                // 存在但目标不存在
                (
                    dir.path().join("dead.lnk"),
                    Some(PathBuf::from("C:\\nowhere\\gone.exe")),
                ),
                // 目标为空（MSI 广告快捷方式）
                (dir.path().join("empty.lnk"), None),
            ]),
            ..Default::default()
        });
        let empty = HashSet::new();

        // .lnk 文件本身不存在
        assert!(is_target_invalid(
            &lnk("C:\\missing.lnk"),
            &empty,
            &platform
        ));
        // .lnk 存在，目标也存在
        let ok = lnk(dir.path().join("ok.lnk").to_str().expect("路径可显示"));
        assert!(!is_target_invalid(&ok, &empty, &platform));
        // .lnk 存在，目标不存在
        let dead = lnk(dir.path().join("dead.lnk").to_str().expect("路径可显示"));
        assert!(is_target_invalid(&dead, &empty, &platform));
        // 目标为空：不算失效
        let empty_target = lnk(dir.path().join("empty.lnk").to_str().expect("路径可显示"));
        assert!(!is_target_invalid(&empty_target, &empty, &platform));
        // 解析报 NotFound（平台层报文件不存在）：失效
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
        // 文件不存在时不用问平台：FakeState 里没有任何配置，
        // 若实现真的去查 shortcut_target 会得到 NotFound，这里验证路径检查先于解析。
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

        // 商店应用：在扫描里有效，不在则失效；AUMID 大小写不敏感
        let aumid = "Vendor.App_8wekyb3d8bbwe!App";
        let known = HashSet::from([aumid.to_lowercase()]);
        let appx = Target::Appx {
            aumid: aumid.to_owned(),
            display: Display::default(),
        };
        assert!(!is_target_invalid(&appx, &known, &platform));
        assert!(is_target_invalid(&appx, &empty, &platform));

        // 网址与系统工具永不失效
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
    fn location_to_reveal_follows_existing_shortcut_target() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let target = touch(dir.path(), "app.exe");
        let shortcut_path = dir.path().join("微信.lnk");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([(shortcut_path.clone(), Some(target.clone()))]),
            ..Default::default()
        });
        let shortcut = lnk(shortcut_path.to_str().expect("路径可显示"));
        assert_eq!(
            location_to_reveal(&shortcut, &platform),
            Some(target),
            "目标存在时应返回解析出的目标"
        );
    }

    #[test]
    fn location_to_reveal_falls_back_to_lnk_when_target_missing() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let shortcut_path = dir.path().join("失效.lnk");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([(
                shortcut_path.clone(),
                Some(PathBuf::from("C:\\nowhere\\gone.exe")),
            )]),
            ..Default::default()
        });
        let shortcut = lnk(shortcut_path.to_str().expect("路径可显示"));
        assert_eq!(
            location_to_reveal(&shortcut, &platform),
            Some(shortcut_path),
            "目标不存在时退回快捷方式自己"
        );
    }

    #[test]
    fn location_to_reveal_falls_back_to_lnk_when_parse_fails() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let shortcut_path = dir.path().join("未配置.lnk");
        // FakeState 里没有这条配置，shortcut_target 会报 NotFound
        let platform = FakePlatform::new(FakeState::default());
        let shortcut = lnk(shortcut_path.to_str().expect("路径可显示"));
        assert_eq!(
            location_to_reveal(&shortcut, &platform),
            Some(shortcut_path),
            "解析报错时退回快捷方式自己"
        );
    }

    #[test]
    fn location_to_reveal_falls_back_to_lnk_when_target_empty() {
        let dir = tempfile::tempdir().expect("临时目录不应失败");
        let shortcut_path = dir.path().join("广告.lnk");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([(shortcut_path.clone(), None)]),
            ..Default::default()
        });
        let shortcut = lnk(shortcut_path.to_str().expect("路径可显示"));
        assert_eq!(
            location_to_reveal(&shortcut, &platform),
            Some(shortcut_path),
            "目标为空（MSI 广告快捷方式）时退回快捷方式自己"
        );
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
            // 同一目标第二次出现：应被去重
            scanned(target.clone(), "应用", LibrarySource::CommonStartMenu),
            // 尚未入库的目标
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
        // 手动添加的文件：不在扫描结果里
        let file_path = touch(dir.path(), "手动文件.txt");
        let file_target = Target::File {
            path: file_path.to_str().expect("路径可显示").to_owned(),
            display: Display {
                name: Some("我的笔记".to_owned()),
                ..Display::default()
            },
        };
        // 失效目标：扫描不再返回它
        let mut layout = Layout::default();
        layout.targets.insert("t-file".to_owned(), file_target);
        layout.targets.insert(
            "t-dead".to_owned(),
            Target::Appx {
                aumid: "Gone.App_8wekyb3d8bbwe!App".to_owned(),
                display: Display::default(),
            },
        );
        // 名称含关键词的手动目标：来源是 None，不应被过滤误伤
        layout.targets.insert(
            "t-uninstall".to_owned(),
            Target::File {
                path: file_path.to_str().expect("路径可显示").to_owned(),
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
        assert_eq!(entry_type(&lnk("C:\\a.lnk")), Some(EntryType::App));
        assert_eq!(
            entry_type(&Target::Appx {
                aumid: "a!b".to_owned(),
                display: Display::default(),
            }),
            Some(EntryType::App)
        );
        assert_eq!(
            entry_type(&Target::Folder {
                path: "C:\\".to_owned(),
                display: Display::default(),
            }),
            Some(EntryType::Folder)
        );
        assert_eq!(
            entry_type(&Target::File {
                path: "C:\\a.txt".to_owned(),
                display: Display::default(),
            }),
            Some(EntryType::File)
        );
        assert_eq!(
            entry_type(&Target::Url {
                url: "https://a.com".to_owned(),
                display: Display::default(),
            }),
            Some(EntryType::Url)
        );
        assert_eq!(
            entry_type(&Target::System {
                tool: SystemTool::Lock,
            }),
            None,
            "系统工具不属于四类"
        );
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
        // 隐藏（t-4）、过滤（t-3）、失效（t-5）默认不显示
        assert_eq!(ids, vec![Some("t-1"), Some("t-2"), Some("t-6")]);
    }

    #[test]
    fn include_flags_relax_each_hiding_reason() {
        let items = sample_items();

        let query = LibraryQuery {
            include_hidden: true,
            ..LibraryQuery::default()
        };
        let ids: Vec<&str> = filter_items(&items, &query)
            .iter()
            .map(|i| i.id.as_deref().expect("测试数据都有 id"))
            .collect();
        assert!(ids.contains(&"t-4"));
        assert!(!ids.contains(&"t-3"));

        let query = LibraryQuery {
            include_filtered: true,
            ..LibraryQuery::default()
        };
        let ids: Vec<&str> = filter_items(&items, &query)
            .iter()
            .map(|i| i.id.as_deref().expect("测试数据都有 id"))
            .collect();
        assert!(ids.contains(&"t-3"));

        let query = LibraryQuery {
            include_invalid: true,
            ..LibraryQuery::default()
        };
        let ids: Vec<&str> = filter_items(&items, &query)
            .iter()
            .map(|i| i.id.as_deref().expect("测试数据都有 id"))
            .collect();
        assert!(ids.contains(&"t-5"));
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

        // 系统工具不属于四类：只在"全部"里出现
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

        let gone = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(r"C:\nowhere\gone.exe")),
        };
        assert!(
            is_target_invalid(&gone, &HashSet::new(), &platform),
            "保存的目标也不在时应判失效"
        );

        let no_snapshot = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: None,
        };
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
        let gone = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(r"C:\nowhere\gone.exe")),
        };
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
        layout.targets.insert(
            "t-1".to_owned(),
            Target::Lnk {
                path: present.to_string_lossy().into_owned(),
                display: Display::default(),
                resolved: None,
            },
        );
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
            Target::Lnk {
                path: resolved_lnk.to_string_lossy().into_owned(),
                display: Display::default(),
                resolved: Some(saved(r"C:\Apps\Other.exe")),
            },
        );
        layout.targets.insert(
            "t-4".to_owned(),
            Target::Lnk {
                path: dir.join("absent.lnk").to_string_lossy().into_owned(),
                display: Display::default(),
                resolved: None,
            },
        );
        let paths = missing_lnk_paths(&layout);
        assert_eq!(
            paths,
            vec![present.clone()],
            "只收集存在且缺快照的快捷方式路径，同路径去重"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
