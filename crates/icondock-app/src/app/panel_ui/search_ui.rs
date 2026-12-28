//! 搜索覆盖层的结果生成（方案 4.5）。
//!
//! 匹配与排序规则全部来自 `icondock_core`（`NameIndex` 匹配、`sort_pinned_first`
//! 的"已加入分页的在前，其余按名称"）；这里只加两件事：
//! 每个 `LibraryItem` 的名称索引缓存（打字每键一次，不能每次重建全部拼音索引），
//! 和 50 条的显示上限。

use icondock_core::library::LibraryItem;
use icondock_core::ordering::sort_pinned_first;
use icondock_core::platform::Platform;
use icondock_core::search::NameIndex;

/// 搜索结果最多显示的条数。
pub const MAX_HITS: usize = 50;

/// 与应用库视图平行的名称索引缓存。`None` 表示还没构建，命中时惰性填充。
pub type IndexCache = Vec<Option<NameIndex>>;

/// 新建一个与应用库视图等长的空索引缓存。
pub fn new_index_cache(len: usize) -> IndexCache {
    vec![None; len]
}

/// 在应用库视图里搜索，返回命中的 `LibraryItem` 下标（按 core 的排序，最多 [`MAX_HITS`] 条）。
pub fn search_with_limit(
    library: &[LibraryItem],
    cache: &mut IndexCache,
    query: &str,
    platform: &dyn Platform,
) -> Vec<usize> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    // 先带上条目引用收集（core 的 sort_pinned_first 按条目取名字，经由这个引用借用）
    let mut hits: Vec<(usize, &LibraryItem)> = library
        .iter()
        .enumerate()
        .filter(|(i, item)| {
            let slot = &mut cache[*i];
            if slot.is_none() {
                *slot = Some(NameIndex::new(&item.name));
            }
            slot.as_ref().expect("上面刚填充").matches(query)
        })
        .collect();
    // 排序复用 core：已加入分页的在前，其余按名称（稳定，同名不乱跳）
    sort_pinned_first(
        &mut hits,
        |(_, item)| item.in_tabs,
        |(_, item)| item.name.as_str(),
        platform,
    );
    let mut hits: Vec<usize> = hits.into_iter().map(|(index, _)| index).collect();
    hits.truncate(MAX_HITS);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::fake::{FakePlatform, FakeState};
    use icondock_core::library::LibraryItem;
    use icondock_core::model::{Display, Target};
    use icondock_core::platform::LibrarySource;

    fn item(id: usize, name: &str, in_tabs: bool) -> LibraryItem {
        LibraryItem {
            id: Some(format!("t-{id}")),
            target: Target::Lnk {
                path: format!("C:\\{id}.lnk"),
                display: Display::default(),
                resolved: None,
            },
            name: name.to_owned(),
            source: Some(LibrarySource::UserStartMenu),
            filtered: false,
            hidden: false,
            in_tabs,
            invalid: false,
        }
    }

    #[test]
    fn 结果不超过五十条() {
        let platform = FakePlatform::new(FakeState::default());
        let library: Vec<LibraryItem> = (0..80)
            .map(|i| item(i, &format!("应用{i}"), false))
            .collect();
        let mut cache = new_index_cache(library.len());
        // "应用" 拼音首字母 yingyong 也能命中；直接用中文名子串
        let hits = search_with_limit(&library, &mut cache, "应用", &platform);
        assert_eq!(hits.len(), MAX_HITS, "80 条命中只显示前 50 条");

        let few: Vec<LibraryItem> = (0..3).map(|i| item(i, "计算器", false)).collect();
        let mut cache = new_index_cache(few.len());
        assert_eq!(
            search_with_limit(&few, &mut cache, "计算", &platform).len(),
            3
        );
        // 空查询没有结果
        assert!(search_with_limit(&few, &mut cache, "   ", &platform).is_empty());
    }

    #[test]
    fn 已加入分页的排在前面其余按名称() {
        let platform = FakePlatform::new(FakeState::default());
        let library = vec![
            item(0, "zeta", false),
            item(1, "alpha", true),
            item(2, "beta", true),
            item(3, "ccc", false),
            item(4, "Alpha 工具", false),
        ];
        let mut cache = new_index_cache(library.len());
        let hits = search_with_limit(&library, &mut cache, "a", &platform);
        let names: Vec<&str> = hits.iter().map(|&i| library[i].name.as_str()).collect();
        // 命中 "a" 的：zeta、alpha、beta、Alpha 工具（ccc 无 a 不命中）
        // 已加入分页的在前（组内按名称：alpha、beta），其余按名称（Alpha 工具、zeta）
        assert_eq!(names, vec!["alpha", "beta", "Alpha 工具", "zeta"]);
    }

    #[test]
    fn 索引缓存惰性构建且跨查询复用() {
        let platform = FakePlatform::new(FakeState::default());
        let library = vec![item(0, "微信", true), item(1, "WeChat", true)];
        let mut cache = new_index_cache(library.len());
        assert!(cache.iter().all(|slot| slot.is_none()), "初始全空");

        let hits = search_with_limit(&library, &mut cache, "wx", &platform);
        assert_eq!(hits, vec![0], "拼音首字母 weixin 的缩写 wx 命中中文条目");
        // 筛选阶段对全部条目惰性建索引；缓存的意义是下一次查询不再重建
        assert!(
            cache.iter().all(|slot| slot.is_some()),
            "本轮查询后索引齐全"
        );

        // 第二次查询复用缓存（同值复建），英文缩写命中英文条目
        let hits2 = search_with_limit(&library, &mut cache, "chat", &platform);
        assert_eq!(hits2, vec![1]);
    }
}
