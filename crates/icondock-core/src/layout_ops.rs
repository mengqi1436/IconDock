//! 所有会修改 [`Layout`] 的操作：分页、条目、显示设置、隐藏、重新定位、
//! 清理孤儿，以及布局的导出与导入（`docs/DESIGN.md` 3.3、4.3、4.7、6.5）。
//!
//! 全部是自由函数，第一个参数是要改的布局。函数只动数据，不弹确认框，
//! 那是界面层的事；也不写文件，保存统一走 [`crate::storage`]。
//!
//! 系统工具分页不在 `tabs` 里（由设置的勾选结果生成，见 6.2），
//! 所以这里对分页没有"不可删除的固定第一项"的保护。

use std::cmp::min;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{
    Display, Entry, IdGenerator, Layout, Settings, Tab, Target, LATEST_SCHEMA_VERSION,
};
use crate::ordering;
use crate::platform::{Platform, ScannedTarget};
use crate::storage::StorageError;

/// 布局操作的错误。说明文字可以直接给用户看。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("找不到分页：{0}")]
    TabNotFound(String),
    #[error("找不到条目：{0}")]
    EntryNotFound(String),
    #[error("找不到目标：{0}")]
    TargetNotFound(String),
    #[error("系统工具没有显示设置")]
    SystemToolDisplay,
}

/// 新建分页时用的基准名。重名时追加序号，如"新分页 2"。
const NEW_TAB_BASE_NAME: &str = "新分页";

/// 新建一个分页，名字不与现有分页重复（"新分页"、"新分页 2"、……）。
/// 返回新分页的 ID。
pub fn create_tab(layout: &mut Layout, ids: &mut IdGenerator) -> String {
    let taken: Vec<&str> = layout.tabs.iter().map(|tab| tab.name.as_str()).collect();
    let mut name = NEW_TAB_BASE_NAME.to_owned();
    let mut number = 2;
    while taken.contains(&name.as_str()) {
        name = format!("{NEW_TAB_BASE_NAME} {number}");
        number += 1;
    }
    let id = ids.next_id("tab", |id| layout.tabs.iter().any(|tab| tab.id == *id));
    layout.tabs.push(Tab {
        id: id.clone(),
        name,
        entries: Vec::new(),
    });
    id
}

/// 重命名一个分页。
pub fn rename_tab(layout: &mut Layout, tab_id: &str, new_name: String) -> Result<(), LayoutError> {
    let tab = layout
        .find_tab_mut(tab_id)
        .ok_or_else(|| LayoutError::TabNotFound(tab_id.to_owned()))?;
    tab.name = new_name;
    Ok(())
}

/// 删除一个分页。分页里的条目一并删除；目标保留（可能被其他分页引用），
/// 无人引用的目标由 [`prune_orphans`] 清理。
pub fn delete_tab(layout: &mut Layout, tab_id: &str) -> Result<(), LayoutError> {
    let index = layout
        .tabs
        .iter()
        .position(|tab| tab.id == tab_id)
        .ok_or_else(|| LayoutError::TabNotFound(tab_id.to_owned()))?;
    let tab = layout.tabs.remove(index);
    for entry_id in tab.entries {
        layout.entries.remove(&entry_id);
    }
    Ok(())
}

/// 拖动分页排序：把一个分页移动到目标位置（越界时贴着末尾）。
pub fn move_tab(layout: &mut Layout, tab_id: &str, to_index: usize) -> Result<(), LayoutError> {
    let from = layout
        .tabs
        .iter()
        .position(|tab| tab.id == tab_id)
        .ok_or_else(|| LayoutError::TabNotFound(tab_id.to_owned()))?;
    let tab = layout.tabs.remove(from);
    let to = min(to_index, layout.tabs.len());
    layout.tabs.insert(to, tab);
    Ok(())
}

/// 把一个目标加入分页，返回新条目的 ID。
///
/// 同一目标已在布局里就复用它的 ID（重命名等显示设置因此全部分页一致）；
/// 不在就分配新 ID 并存入 `targets`。重复加入同一个分页也允许，得到两个条目。
pub fn add_target_to_tab(
    layout: &mut Layout,
    tab_id: &str,
    target: &Target,
    ids: &mut IdGenerator,
) -> Result<String, LayoutError> {
    if layout.find_tab(tab_id).is_none() {
        return Err(LayoutError::TabNotFound(tab_id.to_owned()));
    }
    // 已有同一目标（按身份键，不受 display 与路径大小写/斜杠写法影响）就复用它的 ID 与显示设置
    let key = target.identity_key();
    let target_id = match layout
        .targets
        .iter()
        .find(|(_, existing)| existing.identity_key() == key)
    {
        Some((id, _)) => id.clone(),
        None => {
            let id = ids.next_id("t", |id| layout.targets.contains_key(id));
            layout.targets.insert(id.clone(), target.clone());
            id
        }
    };
    let entry_id = ids.next_id("e", |id| layout.entries.contains_key(id));
    layout
        .entries
        .insert(entry_id.clone(), Entry { target: target_id });
    layout
        .find_tab_mut(tab_id)
        .expect("上面已确认分页存在")
        .entries
        .push(entry_id.clone());
    Ok(entry_id)
}

/// 把一个条目移出分页并删除。目标保留（同一目标可能还有其他条目）。
pub fn remove_entry(layout: &mut Layout, entry_id: &str) -> Result<(), LayoutError> {
    if !layout.entries.remove(entry_id).is_some() {
        return Err(LayoutError::EntryNotFound(entry_id.to_owned()));
    }
    for tab in &mut layout.tabs {
        tab.entries.retain(|id| id != entry_id);
    }
    Ok(())
}

/// 拖动条目排序：把条目移到目标分页的目标位置（越界时贴着末尾）。
/// 条目本体不变，只改分页里的顺序。
pub fn move_entry(
    layout: &mut Layout,
    entry_id: &str,
    to_tab_id: &str,
    to_index: usize,
) -> Result<(), LayoutError> {
    if !layout.entries.contains_key(entry_id) {
        return Err(LayoutError::EntryNotFound(entry_id.to_owned()));
    }
    if layout.find_tab(to_tab_id).is_none() {
        return Err(LayoutError::TabNotFound(to_tab_id.to_owned()));
    }
    for tab in &mut layout.tabs {
        tab.entries.retain(|id| id != entry_id);
    }
    let tab = layout.find_tab_mut(to_tab_id).expect("上面已确认分页存在");
    let to = min(to_index, tab.entries.len());
    tab.entries.insert(to, entry_id.to_owned());
    Ok(())
}

/// 按名称给一个分页里的条目排序。名称与界面显示名同一套三级规则：
/// "显示覆盖、扫描名、目标默认名"，`scanned_names` 就是扫描名来源
/// （键是 [`Target::identity_key()`]，与界面层 `UiState.scanned_names` 同一个表）。
/// 稳定排序：名称相同的条目保持原顺序。
pub fn sort_tab_by_name(
    layout: &mut Layout,
    tab_id: &str,
    scanned_names: &HashMap<String, String>,
    platform: &dyn Platform,
) -> Result<(), LayoutError> {
    let tab = layout
        .find_tab(tab_id)
        .ok_or_else(|| LayoutError::TabNotFound(tab_id.to_owned()))?;
    let mut pairs: Vec<(String, String)> = tab
        .entries
        .iter()
        .map(|entry_id| {
            let name = layout
                .entries
                .get(entry_id)
                .and_then(|entry| layout.targets.get(&entry.target))
                .map(|target| {
                    let scanned = scanned_names
                        .get(&target.identity_key())
                        .map(String::as_str);
                    target.display_name(scanned)
                })
                .unwrap_or_default();
            (entry_id.clone(), name)
        })
        .collect();
    ordering::sort_by_name(&mut pairs, |pair| &pair.1, platform);
    let tab = layout.find_tab_mut(tab_id).expect("上面已确认分页存在");
    tab.entries = pairs.into_iter().map(|(entry_id, _)| entry_id).collect();
    Ok(())
}

/// 修改目标的显示设置（名称、图标、始终以管理员身份运行、参数、工作目录）。
/// 设置存在目标上，所有引用它的条目一起生效（4.3）。
pub fn update_target_display(
    layout: &mut Layout,
    target_id: &str,
    display: Display,
) -> Result<(), LayoutError> {
    let target = layout
        .targets
        .get_mut(target_id)
        .ok_or_else(|| LayoutError::TargetNotFound(target_id.to_owned()))?;
    match target.display_mut() {
        Some(slot) => *slot = display,
        None => return Err(LayoutError::SystemToolDisplay),
    }
    Ok(())
}

/// 在应用库里隐藏一个目标。已隐藏就什么都不做（列表不重复）。
pub fn hide_target(layout: &mut Layout, target_id: &str) {
    if !layout.hidden_targets.iter().any(|id| id == target_id) {
        layout.hidden_targets.push(target_id.to_owned());
    }
}

/// 取消隐藏。目标本来就没隐藏时什么都不做。
pub fn unhide_target(layout: &mut Layout, target_id: &str) {
    layout.hidden_targets.retain(|id| id != target_id);
}

/// "重新定位"（4.3）：把一个失效的条目改成指向另一个目标。
///
/// 新目标已在布局里就复用它的 ID；不在就分配新 ID 存入 `targets`。
/// 原来指向的目标保留，等 [`prune_orphans`] 清理（也许其他分页还在引用它）。
pub fn relocate_entry(
    layout: &mut Layout,
    entry_id: &str,
    new_target: &Target,
    ids: &mut IdGenerator,
) -> Result<(), LayoutError> {
    let entry = layout
        .entries
        .get_mut(entry_id)
        .ok_or_else(|| LayoutError::EntryNotFound(entry_id.to_owned()))?;
    let key = new_target.identity_key();
    let target_id = match layout
        .targets
        .iter()
        .find(|(_, existing)| existing.identity_key() == key)
    {
        Some((id, _)) => id.clone(),
        None => {
            let id = ids.next_id("t", |id| layout.targets.contains_key(id));
            layout.targets.insert(id.clone(), new_target.clone());
            id
        }
    };
    entry.target = target_id;
    Ok(())
}

/// 清理的统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PruneReport {
    /// 删掉的无人引用条目数
    pub entries: usize,
    /// 删掉的无人引用目标数（`hidden_targets` 里引用的目标保留）
    pub targets: usize,
}

/// 清理无人引用的条目与目标。
///
/// - 条目：不在任何分页里的（分页里指向不存在目标的悬空引用不在这里处理）。
/// - 目标：不被任何分页条目引用，**并且**不在 `hidden_targets` 里
///   （隐藏的目标留着，取消隐藏后还能加回分页）。
/// - `hidden_targets` 里指向已不存在目标的悬空 ID 顺带清掉。
pub fn prune_orphans(layout: &mut Layout) -> PruneReport {
    // 收集成 owned 的集合，避免借用与 retain 的可变借用冲突
    let referenced_entries: HashSet<String> = layout
        .referenced_entry_ids()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let before = layout.entries.len();
    layout
        .entries
        .retain(|id, _| referenced_entries.contains(id));
    let entries_removed = before - layout.entries.len();

    let referenced_targets: HashSet<String> = layout
        .referenced_target_ids()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let hidden: HashSet<String> = layout.hidden_targets.iter().cloned().collect();
    let before = layout.targets.len();
    layout
        .targets
        .retain(|id, _| referenced_targets.contains(id) || hidden.contains(id));
    let targets_removed = before - layout.targets.len();

    // 悬空的隐藏记录：目标已经不在了，隐藏条目没有意义
    layout
        .hidden_targets
        .retain(|id| layout.targets.contains_key(id));

    PruneReport {
        entries: entries_removed,
        targets: targets_removed,
    }
}

/// 导出文件的内容：布局加设置，对应 6.5 的"一个 JSON"。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportBundle {
    pub layout: Layout,
    pub settings: Settings,
}

/// 导出成一个 JSON 字符串。图标缓存不包含在内。
pub fn export_json(layout: &Layout, settings: &Settings) -> Result<String, StorageError> {
    let bundle = ExportBundle {
        layout: layout.clone(),
        settings: settings.clone(),
    };
    serde_json::to_string_pretty(&bundle).map_err(StorageError::Serialize)
}

/// 解析导出的 JSON。
pub fn import_json(text: &str) -> Result<ExportBundle, StorageError> {
    serde_json::from_str(text).map_err(StorageError::Serialize)
}

/// 导入一个导出文件：布局按目标的标识匹配当前机器的应用库（6.5）。
///
/// - 匹配上的目标换成当前机器的对象（路径是本机的），同一目标只留一份；
/// - 匹配不上的目标原样保留，之后由失效判定标灰，用户可以重新定位；
/// - 网址、系统工具、文件与文件夹不在扫描结果里，同样原样保留；
/// - 分页与条目的 ID 尽量沿用导出值，与现有数据冲突时生成新的；
/// - 指向不存在目标的悬空条目保留原样，之后由 [`prune_orphans`] 清理。
///
/// 返回导入后的布局与设置；设置由调用方决定是否直接采用。
pub fn import_bundle(
    bundle: ExportBundle,
    scan: &[ScannedTarget],
    ids: &mut IdGenerator,
) -> (Layout, Settings) {
    let imported = bundle.layout;

    // 当前机器的应用库：标识键 -> 第一个匹配的目标
    let mut library_by_key: HashMap<String, &Target> = HashMap::new();
    for scanned in scan {
        library_by_key
            .entry(scanned.target.identity_key())
            .or_insert(&scanned.target);
    }

    let mut out = Layout::default();
    // 标识键 -> 新布局的目标 ID：同一目标（无论匹配与否）只留一份
    let mut id_by_key: HashMap<String, String> = HashMap::new();
    // 旧目标 ID -> 新目标 ID
    let mut target_id_map: HashMap<String, String> = HashMap::new();

    // 按 ID 排序遍历，结果与 HashMap 的遍历顺序无关
    let imported_targets: BTreeMap<&String, &Target> = imported.targets.iter().collect();
    for (old_id, target) in imported_targets {
        let key = target.identity_key();
        if let Some(existing) = id_by_key.get(&key) {
            target_id_map.insert(old_id.clone(), existing.clone());
            continue;
        }
        let new_id = match library_by_key.get(&key) {
            Some(library_target) => {
                // 匹配到当前机器：用库里的目标对象，ID 一律新分配
                let id = ids.next_id("t", |id| out.targets.contains_key(id));
                out.targets.insert(id.clone(), (*library_target).clone());
                id
            }
            None => {
                // 匹配不上：原样保留；ID 尽量沿用导出值
                let id = reuse_or_new(old_id, "t", |id| out.targets.contains_key(id), ids);
                out.targets.insert(id.clone(), target.clone());
                id
            }
        };
        id_by_key.insert(key, new_id.clone());
        target_id_map.insert(old_id.clone(), new_id);
    }

    for tab in &imported.tabs {
        let new_tab_id = reuse_or_new(
            &tab.id,
            "tab",
            |id| out.tabs.iter().any(|t| t.id == *id),
            ids,
        );
        let mut new_entries = Vec::new();
        for old_entry_id in &tab.entries {
            let Some(entry) = imported.entries.get(old_entry_id) else {
                // 分页里指向不存在条目的引用：丢弃
                continue;
            };
            let new_entry_id =
                reuse_or_new(old_entry_id, "e", |id| out.entries.contains_key(id), ids);
            let new_target_id = target_id_map
                .get(&entry.target)
                .cloned()
                .unwrap_or_else(|| entry.target.clone());
            out.entries.insert(
                new_entry_id.clone(),
                Entry {
                    target: new_target_id,
                },
            );
            new_entries.push(new_entry_id);
        }
        out.tabs.push(Tab {
            id: new_tab_id,
            name: tab.name.clone(),
            entries: new_entries,
        });
    }

    for hidden in &imported.hidden_targets {
        let mapped = target_id_map
            .get(hidden)
            .cloned()
            .unwrap_or_else(|| hidden.clone());
        if !out.hidden_targets.contains(&mapped) {
            out.hidden_targets.push(mapped);
        }
    }
    out.panel = imported.panel;
    out.schema_version = LATEST_SCHEMA_VERSION;
    (out, bundle.settings)
}

/// 优先沿用旧 ID，冲突时生成新的。
fn reuse_or_new(
    preferred: &str,
    prefix: &str,
    is_taken: impl Fn(&str) -> bool,
    ids: &mut IdGenerator,
) -> String {
    if !is_taken(preferred) {
        preferred.to_owned()
    } else {
        ids.next_id(prefix, is_taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};
    use crate::model::{IdGenerator, SystemTool};

    fn platform() -> FakePlatform {
        FakePlatform::new(FakeState::default())
    }

    fn lnk(path: &str) -> Target {
        Target::Lnk {
            path: path.to_owned(),
            display: Display::default(),
            resolved: None,
        }
    }

    fn system(tool: SystemTool) -> Target {
        Target::System { tool }
    }

    fn new_ids() -> IdGenerator {
        IdGenerator::with_seed(0x42)
    }

    #[test]
    fn create_tab_generates_unique_names_and_ids() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let first = create_tab(&mut layout, &mut ids);
        assert_eq!(layout.find_tab(&first).expect("应有分页").name, "新分页");
        let second = create_tab(&mut layout, &mut ids);
        assert_eq!(layout.find_tab(&second).expect("应有分页").name, "新分页 2");

        // 名字被占用时跳号
        let mut layout = Layout::default();
        layout.tabs.push(Tab {
            id: "tab-x".to_owned(),
            name: "新分页".to_owned(),
            entries: Vec::new(),
        });
        layout.tabs.push(Tab {
            id: "tab-y".to_owned(),
            name: "新分页 2".to_owned(),
            entries: Vec::new(),
        });
        let mut ids = new_ids();
        let id = create_tab(&mut layout, &mut ids);
        assert_eq!(layout.find_tab(&id).expect("应有分页").name, "新分页 3");
        // ID 不与已有的重复
        assert_ne!(id, "tab-x");
        assert_ne!(id, "tab-y");
    }

    #[test]
    fn rename_tab_works_and_reports_missing() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let id = create_tab(&mut layout, &mut ids);
        rename_tab(&mut layout, &id, "工作".to_owned()).expect("重命名不应失败");
        assert_eq!(layout.find_tab(&id).expect("应有分页").name, "工作");
        assert_eq!(
            rename_tab(&mut layout, "tab-none", "x".to_owned()),
            Err(LayoutError::TabNotFound("tab-none".to_owned()))
        );
    }

    #[test]
    fn delete_tab_removes_its_entries_but_keeps_targets() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let target = lnk("C:\\a.lnk");
        let tab1 = create_tab(&mut layout, &mut ids);
        let tab2 = create_tab(&mut layout, &mut ids);
        let entry = add_target_to_tab(&mut layout, &tab1, &target, &mut ids).expect("加入不应失败");
        let entry2 =
            add_target_to_tab(&mut layout, &tab2, &target, &mut ids).expect("加入不应失败");

        delete_tab(&mut layout, &tab1).expect("删除不应失败");
        assert!(layout.find_tab(&tab1).is_none());
        assert!(!layout.entries.contains_key(&entry), "条目应随分页删除");
        assert!(layout.entries.contains_key(&entry2), "其他分页的条目保留");
        assert_eq!(layout.targets.len(), 1, "目标保留");
        assert_eq!(
            delete_tab(&mut layout, &tab1),
            Err(LayoutError::TabNotFound(tab1.clone()))
        );
    }

    #[test]
    fn move_tab_reorders_and_clamps() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let a = create_tab(&mut layout, &mut ids);
        let b = create_tab(&mut layout, &mut ids);
        let c = create_tab(&mut layout, &mut ids);
        move_tab(&mut layout, &a, 2).expect("移动不应失败");
        let order: Vec<&str> = layout.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(order, vec![b.as_str(), c.as_str(), a.as_str()]);
        // 越界贴末尾
        move_tab(&mut layout, &b, 99).expect("移动不应失败");
        let order: Vec<&str> = layout.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(order, vec![c.as_str(), a.as_str(), b.as_str()]);
        assert_eq!(
            move_tab(&mut layout, "tab-none", 0),
            Err(LayoutError::TabNotFound("tab-none".to_owned()))
        );
    }

    #[test]
    fn add_target_reuses_existing_target_id() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let target = lnk("C:\\a.lnk");
        let entry1 = add_target_to_tab(&mut layout, &tab, &target, &mut ids).expect("加入不应失败");
        let entry2 =
            add_target_to_tab(&mut layout, &tab, &target, &mut ids).expect("再次加入不应失败");
        assert_ne!(entry1, entry2, "两次加入得到两个条目");
        assert_eq!(
            layout.entries[&entry1].target, layout.entries[&entry2].target,
            "复用同一目标 ID"
        );
        assert_eq!(layout.targets.len(), 1);

        // 分页不存在
        assert_eq!(
            add_target_to_tab(&mut layout, "tab-none", &target, &mut ids),
            Err(LayoutError::TabNotFound("tab-none".to_owned()))
        );
    }

    #[test]
    fn remove_entry_deletes_and_reports_missing() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let entry = add_target_to_tab(&mut layout, &tab, &lnk("C:\\a.lnk"), &mut ids)
            .expect("加入不应失败");
        remove_entry(&mut layout, &entry).expect("移出不应失败");
        assert!(!layout.entries.contains_key(&entry));
        assert!(layout.find_tab(&tab).expect("分页还在").entries.is_empty());
        assert_eq!(layout.targets.len(), 1, "目标保留，等清理");
        assert_eq!(
            remove_entry(&mut layout, &entry),
            Err(LayoutError::EntryNotFound(entry.clone()))
        );
    }

    #[test]
    fn move_entry_moves_within_and_across_tabs() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab1 = create_tab(&mut layout, &mut ids);
        let tab2 = create_tab(&mut layout, &mut ids);
        let e1 = add_target_to_tab(&mut layout, &tab1, &lnk("C:\\1.lnk"), &mut ids)
            .expect("加入不应失败");
        let e2 = add_target_to_tab(&mut layout, &tab1, &lnk("C:\\2.lnk"), &mut ids)
            .expect("加入不应失败");
        let e3 = add_target_to_tab(&mut layout, &tab1, &lnk("C:\\3.lnk"), &mut ids)
            .expect("加入不应失败");

        // 同一分页内移动：e1 移到末尾
        move_entry(&mut layout, &e1, &tab1, 99).expect("移动不应失败");
        assert_eq!(
            layout.find_tab(&tab1).expect("分页应在").entries,
            vec![e2.clone(), e3.clone(), e1.clone()]
        );
        // 跨分页移动到开头
        move_entry(&mut layout, &e2, &tab2, 0).expect("移动不应失败");
        assert_eq!(
            layout.find_tab(&tab2).expect("分页应在").entries,
            vec![e2.clone()]
        );
        assert_eq!(
            layout.find_tab(&tab1).expect("分页应在").entries,
            vec![e3.clone(), e1.clone()]
        );
        // 条目本体不变
        assert!(layout.entries.contains_key(&e2));

        assert_eq!(
            move_entry(&mut layout, "e-none", &tab1, 0),
            Err(LayoutError::EntryNotFound("e-none".to_owned()))
        );
        assert_eq!(
            move_entry(&mut layout, &e1, "tab-none", 0),
            Err(LayoutError::TabNotFound("tab-none".to_owned()))
        );
    }

    #[test]
    fn sort_tab_by_name_uses_display_override_and_is_stable() {
        let platform = platform();
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let mut named = lnk("C:\\丙.lnk");
        named.display_mut().expect("应有 display").name = Some("甲".to_owned());
        let e_named = add_target_to_tab(&mut layout, &tab, &named, &mut ids).expect("");
        let e_b = add_target_to_tab(&mut layout, &tab, &lnk("C:\\乙.lnk"), &mut ids).expect("");
        let e_a = add_target_to_tab(&mut layout, &tab, &lnk("C:\\甲.lnk"), &mut ids).expect("");
        let e_sys =
            add_target_to_tab(&mut layout, &tab, &system(SystemTool::Lock), &mut ids).expect("");

        sort_tab_by_name(&mut layout, &tab, &HashMap::new(), &platform).expect("排序不应失败");
        let order: Vec<&str> = layout
            .find_tab(&tab)
            .expect("")
            .entries
            .iter()
            .map(String::as_str)
            .collect();
        // fake 的比较是小写码点序：丙.lnk 覆盖名"甲"与甲.lnk 默认名"甲"同名 → 稳定保持原序；
        // 码点 乙(4E59) < 甲(7532) < 锁(9501)：乙、甲、甲、锁定。同名"甲"的两个条目保持先后。
        assert_eq!(order.len(), 4);
        assert_eq!(order[0], e_b.as_str(), "乙 在前（码点序）");
        assert_eq!(order[1], e_named.as_str(), "同名的显示覆盖条目");
        assert_eq!(order[2], e_a.as_str(), "同名的原始条目保持后到");
        assert_eq!(order[3], e_sys.as_str(), "锁定 最后");
        assert_eq!(
            sort_tab_by_name(&mut layout, "tab-none", &HashMap::new(), &platform),
            Err(LayoutError::TabNotFound("tab-none".to_owned()))
        );
    }

    #[test]
    fn sort_tab_by_name_uses_the_scanned_name() {
        let platform = platform();
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        // 商店应用：目标默认名是 AUMID 末段 "App"，扫描名才是界面显示的"计算器"
        let appx = Target::Appx {
            aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned(),
            display: Display::default(),
        };
        let e_appx = add_target_to_tab(&mut layout, &tab, &appx, &mut ids).expect("");
        let e_lnk =
            add_target_to_tab(&mut layout, &tab, &lnk("C:\\chrome.lnk"), &mut ids).expect("");

        let scanned_names = HashMap::from([
            (appx.identity_key(), "计算器".to_owned()),
            (lnk("C:\\chrome.lnk").identity_key(), "Chrome".to_owned()),
        ]);
        sort_tab_by_name(&mut layout, &tab, &scanned_names, &platform).expect("排序不应失败");
        let order: Vec<&str> = layout
            .find_tab(&tab)
            .expect("")
            .entries
            .iter()
            .map(String::as_str)
            .collect();
        // fake 的比较是小写码点序：显示名 "Chrome" < "计算器"。按目标默认名排
        // 则 "app" < "chrome"，计算器会排到最前——所以 Chrome 在前证明用了扫描名。
        assert_eq!(order, vec![e_lnk.as_str(), e_appx.as_str()]);

        // 显示覆盖仍优先于扫描名：把快捷方式改名为"龙"（码点 U+9F99 大于
        // "计"的 U+8BA1），排序应按覆盖名把它排到最后。
        let lnk_id = layout.entries[&e_lnk].target.clone();
        let mut display = layout.targets[&lnk_id]
            .display()
            .expect("应有 display")
            .clone();
        display.name = Some("龙".to_owned());
        update_target_display(&mut layout, &lnk_id, display).expect("改显示名不应失败");
        sort_tab_by_name(&mut layout, &tab, &scanned_names, &platform).expect("排序不应失败");
        let order: Vec<&str> = layout
            .find_tab(&tab)
            .expect("")
            .entries
            .iter()
            .map(String::as_str)
            .collect();
        // 覆盖名"龙" > "计算器"，计算器在前；若还按扫描名 Chrome 排，快捷方式应在前
        assert_eq!(
            order,
            vec![e_appx.as_str(), e_lnk.as_str()],
            "按覆盖名龙排最后：{order:?}"
        );
    }

    #[test]
    fn update_target_display_applies_everywhere() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab1 = create_tab(&mut layout, &mut ids);
        let tab2 = create_tab(&mut layout, &mut ids);
        let target = lnk("C:\\a.lnk");
        let e1 = add_target_to_tab(&mut layout, &tab1, &target, &mut ids).expect("");
        let e2 = add_target_to_tab(&mut layout, &tab2, &target, &mut ids).expect("");
        let target_id = layout.entries[&e1].target.clone();

        let display = Display {
            name: Some("新名字".to_owned()),
            run_as_admin: true,
            ..Display::default()
        };
        update_target_display(&mut layout, &target_id, display).expect("更新不应失败");

        // 两个分页里的条目都拿到新设置（同一目标）
        for entry_id in [e1, e2] {
            let tid = &layout.entries[&entry_id].target;
            let target = &layout.targets[tid];
            let display = target.display().expect("应有 display");
            assert_eq!(display.name.as_deref(), Some("新名字"));
            assert!(display.run_as_admin);
        }

        // 系统工具没有显示设置
        let sys_id = "t-sys".to_owned();
        layout
            .targets
            .insert(sys_id.clone(), system(SystemTool::Lock));
        assert_eq!(
            update_target_display(&mut layout, &sys_id, Display::default()),
            Err(LayoutError::SystemToolDisplay)
        );
        assert_eq!(
            update_target_display(&mut layout, "t-none", Display::default()),
            Err(LayoutError::TargetNotFound("t-none".to_owned()))
        );
    }

    #[test]
    fn hide_and_unhide_are_idempotent() {
        let mut layout = Layout::default();
        hide_target(&mut layout, "t-1");
        hide_target(&mut layout, "t-1");
        assert_eq!(
            layout.hidden_targets,
            vec!["t-1".to_owned()],
            "重复隐藏不重复记录"
        );
        assert!(layout.is_target_hidden("t-1"));

        unhide_target(&mut layout, "t-1");
        assert!(layout.hidden_targets.is_empty());
        // 取消一个不存在的隐藏也不出错
        unhide_target(&mut layout, "t-1");
        assert!(layout.hidden_targets.is_empty());
    }

    #[test]
    fn relocate_entry_reuses_or_creates_targets() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let old = lnk("C:\\old.lnk");
        let entry = add_target_to_tab(&mut layout, &tab, &old, &mut ids).expect("");
        let old_target_id = layout.entries[&entry].target.clone();

        // 重新定位到一个新目标
        let new_target = lnk("C:\\new.lnk");
        relocate_entry(&mut layout, &entry, &new_target, &mut ids).expect("重新定位不应失败");
        let new_target_id = layout.entries[&entry].target.clone();
        assert_ne!(new_target_id, old_target_id);
        assert!(
            layout.targets.contains_key(&old_target_id),
            "旧目标留给清理"
        );
        assert_eq!(layout.targets[&new_target_id], new_target);

        // 重新定位到已有目标：复用 ID
        let another = add_target_to_tab(&mut layout, &tab, &new_target, &mut ids).expect("");
        relocate_entry(&mut layout, &entry, &new_target, &mut ids).expect("");
        assert_eq!(
            layout.entries[&entry].target, layout.entries[&another].target,
            "复用目标 ID"
        );
        assert_eq!(layout.targets.len(), 2, "没有多余目标");

        assert_eq!(
            relocate_entry(&mut layout, "e-none", &new_target, &mut ids),
            Err(LayoutError::EntryNotFound("e-none".to_owned()))
        );
    }

    #[test]
    fn prune_orphans_keeps_referenced_and_hidden_targets() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let used = lnk("C:\\used.lnk");
        let e1 = add_target_to_tab(&mut layout, &tab, &used, &mut ids).expect("");
        let used_id = layout.entries[&e1].target.clone();

        // 悬空条目（不在分页里），连同它指向的无人引用目标
        layout
            .targets
            .insert("t-orphan".to_owned(), lnk("C:\\orphan.lnk"));
        layout.entries.insert(
            "e-orphan".to_owned(),
            Entry {
                target: "t-orphan".to_owned(),
            },
        );
        // 分页里的悬空引用
        layout
            .find_tab_mut(&tab)
            .expect("")
            .entries
            .push("e-dangling".to_owned());
        // 无人引用的目标
        layout
            .targets
            .insert("t-lonely".to_owned(), lnk("C:\\lonely.lnk"));
        // 隐藏但无人引用的目标：要保留
        layout
            .targets
            .insert("t-hidden".to_owned(), lnk("C:\\hidden.lnk"));
        layout.hidden_targets.push("t-hidden".to_owned());
        // 悬空的隐藏记录：清理
        layout.hidden_targets.push("t-ghost".to_owned());

        let report = prune_orphans(&mut layout);
        assert_eq!(report.entries, 1, "悬空条目 e-orphan 被清理");
        assert_eq!(report.targets, 2, "t-orphan 与 t-lonely 被清理");
        assert!(layout.entries.contains_key(&e1));
        assert!(layout.targets.contains_key(&used_id));
        assert!(layout.targets.contains_key("t-hidden"), "隐藏的目标保留");
        assert_eq!(
            layout.hidden_targets,
            vec!["t-hidden".to_owned()],
            "悬空的隐藏记录被清理"
        );
        assert!(
            layout
                .find_tab(&tab)
                .expect("分页应在")
                .entries
                .contains(&"e-dangling".to_owned()),
            "分页里的悬空引用不由 prune 处理"
        );
    }

    #[test]
    fn prune_on_clean_layout_does_nothing() {
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let tab = create_tab(&mut layout, &mut ids);
        let e = add_target_to_tab(&mut layout, &tab, &lnk("C:\\a.lnk"), &mut ids).expect("");
        let report = prune_orphans(&mut layout);
        assert_eq!(report, PruneReport::default());
        assert!(layout.entries.contains_key(&e));
    }

    #[test]
    fn export_and_import_json_round_trip() {
        let layout = Layout::default();
        let settings = Settings::default();
        let json = export_json(&layout, &settings).expect("导出不应失败");
        let bundle = import_json(&json).expect("导入不应失败");
        assert_eq!(bundle.layout, layout);
        assert_eq!(bundle.settings, settings);

        // 坏数据报错
        assert!(import_json("{ 不是 JSON").is_err());
        assert!(
            import_json(r#"{ "layout": {} }"#).is_err(),
            "缺 settings 报错"
        );
    }

    #[test]
    fn import_matches_library_targets_and_keeps_the_rest() {
        let mut bundle_layout = Layout::default();
        bundle_layout
            .targets
            .insert("t-lnk".to_owned(), lnk("C:\\PROGRA~1\\应用\\主程序.lnk"));
        bundle_layout
            .targets
            .insert("t-lnk-case".to_owned(), lnk("c:/progra~1/应用/主程序.lnk"));
        bundle_layout.targets.insert(
            "t-url".to_owned(),
            Target::Url {
                url: "https://example.com".to_owned(),
                display: Display::default(),
            },
        );
        bundle_layout.targets.insert(
            "t-file".to_owned(),
            Target::File {
                path: "C:\\文档\\说明.txt".to_owned(),
                display: Display::default(),
            },
        );
        bundle_layout.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "导入的分页".to_owned(),
            entries: vec!["e-1".to_owned(), "e-2".to_owned()],
        });
        bundle_layout.entries.insert(
            "e-1".to_owned(),
            Entry {
                target: "t-lnk".to_owned(),
            },
        );
        bundle_layout.entries.insert(
            "e-2".to_owned(),
            Entry {
                target: "t-lnk-case".to_owned(),
            },
        );
        bundle_layout.hidden_targets.push("t-file".to_owned());
        let bundle = ExportBundle {
            layout: bundle_layout,
            settings: Settings::default(),
        };

        // 当前机器的应用库：同一个快捷方式的另一种大小写写法
        let scan = vec![ScannedTarget {
            target: lnk("c:/progra~1/应用/主程序.lnk"),
            name: "主程序".to_owned(),
            source: crate::platform::LibrarySource::UserStartMenu,
        }];
        let mut ids = new_ids();
        let (layout, _settings) = import_bundle(bundle, &scan, &mut ids);

        // 两个导入目标匹配同一台机器的目标：合并为一个，且用库里的对象
        let lnk_ids: Vec<&String> = layout
            .targets
            .iter()
            .filter(|(_, t)| matches!(t, Target::Lnk { .. }))
            .map(|(id, _)| id)
            .collect();
        assert_eq!(lnk_ids.len(), 1, "同一目标合并为一个：{lnk_ids:?}");
        let merged = layout
            .targets
            .values()
            .find(|t| matches!(t, Target::Lnk { .. }))
            .expect("应有 lnk");
        assert_eq!(*merged, scan[0].target, "匹配上的目标用当前机器的对象");

        // 两个条目都指向合并后的目标
        let e1_target = &layout.entries["e-1"].target;
        let e2_target = &layout.entries["e-2"].target;
        assert_eq!(e1_target, e2_target);

        // 网址与文件不在扫描里：原样保留（网址永不失效，文件由路径存在性判定）
        assert!(layout
            .targets
            .values()
            .any(|t| matches!(t, Target::Url { url, .. } if url == "https://example.com")));
        assert!(layout
            .targets
            .values()
            .any(|t| matches!(t, Target::File { path, .. } if path == "C:\\文档\\说明.txt")));
        // 隐藏记录跟随映射；未匹配的目标保留原 ID
        assert_eq!(layout.hidden_targets, vec!["t-file".to_owned()]);
        assert!(layout.targets.contains_key("t-file"), "未匹配目标保留原 ID");
        assert_eq!(layout.schema_version, LATEST_SCHEMA_VERSION);
        assert_eq!(layout.tabs[0].name, "导入的分页");
    }

    #[test]
    fn import_resolves_id_conflicts_with_existing_ids() {
        // 不冲突时沿用导出 ID
        let mut layout1 = Layout::default();
        layout1.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "分页".to_owned(),
            entries: Vec::new(),
        });
        let bundle1 = ExportBundle {
            layout: layout1,
            settings: Settings::default(),
        };
        let mut ids = new_ids();
        let (first, _) = import_bundle(bundle1, &[], &mut ids);
        assert_eq!(first.tabs[0].id, "tab-1", "不冲突时沿用导出 ID");

        // 冲突场景：两个分页引用同一个条目 ID，第二次引用要生成新条目
        let mut layout2 = Layout::default();
        layout2.entries.insert(
            "e-1".to_owned(),
            Entry {
                target: "t-1".to_owned(),
            },
        );
        layout2.targets.insert(
            "t-1".to_owned(),
            Target::Url {
                url: "https://a.com".to_owned(),
                display: Display::default(),
            },
        );
        layout2.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "第一个".to_owned(),
            entries: vec!["e-1".to_owned()],
        });
        layout2.tabs.push(Tab {
            id: "tab-2".to_owned(),
            name: "第二个".to_owned(),
            entries: vec!["e-1".to_owned()],
        });
        let bundle2 = ExportBundle {
            layout: layout2,
            settings: Settings::default(),
        };
        let (second, _) = import_bundle(bundle2, &[], &mut ids);
        assert_eq!(second.tabs[0].id, "tab-1");
        assert_eq!(second.tabs[1].id, "tab-2");
        assert_eq!(
            second.tabs[0].entries,
            vec!["e-1".to_owned()],
            "第一次引用沿用 ID"
        );
        assert_ne!(
            second.tabs[1].entries[0], "e-1",
            "第二次引用与已占用的条目 ID 冲突，要生成新 ID"
        );
        assert_eq!(second.entries.len(), 2, "两个条目都存在");
        assert_eq!(
            second.entries[&second.tabs[1].entries[0]].target, second.entries["e-1"].target,
            "新条目指向同一个合并后的目标"
        );
    }

    #[test]
    fn import_drops_dangling_tab_references_but_keeps_dangling_targets() {
        let mut bundle_layout = Layout::default();
        bundle_layout.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "分页".to_owned(),
            entries: vec!["e-missing".to_owned()],
        });
        // 条目存在但指向不存在的目标：保留（之后判失效）
        bundle_layout.entries.insert(
            "e-dangling".to_owned(),
            Entry {
                target: "t-ghost".to_owned(),
            },
        );
        bundle_layout.tabs.push(Tab {
            id: "tab-2".to_owned(),
            name: "分页2".to_owned(),
            entries: vec!["e-dangling".to_owned()],
        });
        let bundle = ExportBundle {
            layout: bundle_layout,
            settings: Settings::default(),
        };
        let mut ids = new_ids();
        let (layout, _) = import_bundle(bundle, &[], &mut ids);
        // e-missing 不在 entries 里，被丢弃；tab-1 变成空分页
        assert!(layout.entries.is_empty() || !layout.entries.contains_key("e-missing"));
        assert!(layout
            .find_tab("tab-1")
            .expect("分页保留")
            .entries
            .is_empty());
        // e-dangling 保留，悬空目标 ID 原样带着
        assert_eq!(layout.entries["e-dangling"].target, "t-ghost");
        assert!(
            !layout.targets.contains_key("t-ghost"),
            "悬空目标本体不存在"
        );
    }

    /// 固定种子的 xorshift64*（种子非 0），随机序列测试不引依赖用。
    fn next_random(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// 八成取真实 id，两成取幽灵 id：Err 路径保持常被踩到。
    fn pick_id(state: &mut u64, ghost: &str, reals: &[String]) -> String {
        if !reals.is_empty() && next_random(state) % 10 < 8 {
            reals[(next_random(state) % reals.len() as u64) as usize].clone()
        } else {
            ghost.to_owned()
        }
    }

    #[test]
    fn random_operation_sequences_keep_the_promised_invariants() {
        let platform = platform();
        let mut layout = Layout::default();
        let mut ids = new_ids();
        let mut state = 0x5851_5C00_1234_5678u64;
        // 目标路径池：有限集合，让"复用已有目标 ID"的分支也被踩到
        const POOL: [&str; 5] = [
            "C:\\a.lnk",
            "C:\\b.lnk",
            "C:\\c.lnk",
            "C:\\d.lnk",
            "C:\\e.lnk",
        ];
        // 见证清单：成功加入分页、且此后没人删过的条目
        let mut witnessed: Vec<(String, String)> = Vec::new();
        // Err 路径的命中数：序列必须踩到足够多的失败分支，否则性质一形同虚设
        let mut err_count: usize = 0;

        for step in 0..150 {
            let before = layout.clone();
            let real_tabs: Vec<String> = layout.tabs.iter().map(|t| t.id.clone()).collect();
            let real_entries: Vec<String> = layout.entries.keys().cloned().collect();

            let mut failed = false;
            match next_random(&mut state) % 8 {
                0 => {
                    create_tab(&mut layout, &mut ids);
                }
                1 => {
                    let tab = pick_id(&mut state, "tab-ghost", &real_tabs);
                    let which = next_random(&mut state) % POOL.len() as u64;
                    let target = lnk(POOL[which as usize]);
                    match add_target_to_tab(&mut layout, &tab, &target, &mut ids) {
                        Ok(entry) => witnessed.push((entry, tab)),
                        Err(_) => failed = true,
                    }
                }
                2 => {
                    let entry = pick_id(&mut state, "e-ghost", &real_entries);
                    let to_tab = pick_id(&mut state, "tab-ghost", &real_tabs);
                    let to_index = (next_random(&mut state) % 8) as usize;
                    match move_entry(&mut layout, &entry, &to_tab, to_index) {
                        Ok(()) => {
                            for witness in &mut witnessed {
                                if witness.0 == entry {
                                    witness.1 = to_tab.clone();
                                }
                            }
                        }
                        Err(_) => failed = true,
                    }
                }
                3 => {
                    let entry = pick_id(&mut state, "e-ghost", &real_entries);
                    match remove_entry(&mut layout, &entry) {
                        Ok(()) => witnessed.retain(|(e, _)| e != &entry),
                        Err(_) => failed = true,
                    }
                }
                4 => {
                    let tab = pick_id(&mut state, "tab-ghost", &real_tabs);
                    match delete_tab(&mut layout, &tab) {
                        Ok(()) => witnessed.retain(|(_, t)| t != &tab),
                        Err(_) => failed = true,
                    }
                }
                5 => {
                    let tab = pick_id(&mut state, "tab-ghost", &real_tabs);
                    let to_index = (next_random(&mut state) % 8) as usize;
                    if move_tab(&mut layout, &tab, to_index).is_err() {
                        failed = true;
                    }
                }
                6 => {
                    let entry = pick_id(&mut state, "e-ghost", &real_entries);
                    let which = next_random(&mut state) % POOL.len() as u64;
                    let target = lnk(POOL[which as usize]);
                    if relocate_entry(&mut layout, &entry, &target, &mut ids).is_err() {
                        failed = true;
                    }
                }
                _ => {
                    let tab = pick_id(&mut state, "tab-ghost", &real_tabs);
                    if sort_tab_by_name(&mut layout, &tab, &HashMap::new(), &platform).is_err() {
                        failed = true;
                    }
                }
            }

            // 承诺一：返回 Err 的操作不改动布局
            if failed {
                err_count += 1;
                assert_eq!(layout, before, "第 {step} 步返回 Err 却改动了布局");
            }
            // 承诺二：分页 id 两两不同
            let tab_ids: HashSet<&str> = layout.tabs.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(
                tab_ids.len(),
                layout.tabs.len(),
                "第 {step} 步后分页 id 重复"
            );
            // 承诺三：成功加入且无人删除的条目仍在分页 entries 里
            witnessed.retain(|(entry, tab)| {
                if !layout.entries.contains_key(entry) {
                    return false; // 已被删，见证结束
                }
                match layout.find_tab(tab) {
                    Some(t) => {
                        assert!(
                            t.entries.contains(entry),
                            "第 {step} 步后条目 {entry} 不在分页 {tab} 的 entries 里"
                        );
                        true
                    }
                    None => false, // 分页已删，见证结束
                }
            });
        }
        assert!(
            err_count >= 20,
            "150 步里只踩到 {err_count} 次 Err，失败分支覆盖不足"
        );
    }
}
