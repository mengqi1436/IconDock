//! 搜索覆盖层的结果生成：匹配与排序走 `icondock_core`，这里只做名称索引缓存和 50 条上限，
//! 避免每敲一个字都重建全部拼音索引。

use icondock_core::library::LibraryItem;
use icondock_core::ordering::sort_pinned_first;
use icondock_core::platform::Platform;
use icondock_core::search::NameIndex;

/// 搜索结果最多显示的条数。
pub const MAX_HITS: usize = 50;

/// 与 `library` 按下标一一对应的名称索引缓存，用到时才填。
pub type IndexCache = Vec<Option<NameIndex>>;

pub fn new_index_cache(len: usize) -> IndexCache {
    vec![None; len]
}

/// 返回命中的 `library` 下标：已加入分页的在前，其余按名称排，最多 [`MAX_HITS`] 条。
pub fn search_with_limit(
    library: &[LibraryItem],
    cache: &mut IndexCache,
    query: &str,
    platform: &dyn Platform,
) -> Vec<usize> {
    if query.trim().is_empty() {
        return Vec::new();
    }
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
        let hits = search_with_limit(&library, &mut cache, "应用", &platform);
        assert_eq!(hits.len(), MAX_HITS, "80 条命中只显示前 50 条");

        let few: Vec<LibraryItem> = (0..3).map(|i| item(i, "计算器", false)).collect();
        let mut cache = new_index_cache(few.len());
        assert_eq!(
            search_with_limit(&few, &mut cache, "计算", &platform).len(),
            3
        );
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
        assert!(
            cache.iter().all(|slot| slot.is_some()),
            "本轮查询后索引齐全"
        );

        let hits2 = search_with_limit(&library, &mut cache, "chat", &platform);
        assert_eq!(hits2, vec![1]);
    }
}
