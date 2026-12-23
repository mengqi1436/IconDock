//! 名称排序。比较逻辑一律来自 [`Platform::compare_names`]（拼音序、不区分大小写），
//! 这里只负责把它组合成常用的排序方式。两个函数都是稳定排序：比较相等的元素
//! 保持原来的先后顺序。

use crate::platform::Platform;

/// 按名称排序。名称相等的元素保持原有顺序（Rust 的 `sort_by` 是稳定排序）。
pub fn sort_by_name<T>(items: &mut [T], name_of: impl Fn(&T) -> &str, platform: &dyn Platform) {
    items.sort_by(|a, b| platform.compare_names(name_of(a), name_of(b)));
}

/// 已固定的排前面，其余按名称排序。
///
/// 搜索结果排序用这个：`pinned_of` 返回"已加入分页"，已加入的条目排在前面，
/// 未加入的按名称跟在后面。稳定排序保证名称相同的条目不乱跳。
pub fn sort_pinned_first<T>(
    items: &mut [T],
    pinned_of: impl Fn(&T) -> bool,
    name_of: impl Fn(&T) -> &str,
    platform: &dyn Platform,
) {
    items.sort_by(|a, b| {
        // false < true，反过来比较让 true（已固定）排在前面
        let pinned = pinned_of(b).cmp(&pinned_of(a));
        pinned.then_with(|| platform.compare_names(name_of(a), name_of(b)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};

    /// FakePlatform 的比较是小写码点序：数字与大写字母在中文之前。
    fn platform() -> FakePlatform {
        FakePlatform::new(FakeState::default())
    }

    #[test]
    fn sort_by_name_uses_the_platform_comparison() {
        let platform = platform();
        let mut names = vec!["计算器", "browser", "Airport", "7-Zip", "airport"];
        sort_by_name(&mut names, |n| n, &platform);
        // fake 的 compare_names 是小写码点序，同名不同大小写保持原序（稳定）
        assert_eq!(
            names,
            vec!["7-Zip", "Airport", "airport", "browser", "计算器"]
        );
    }

    #[test]
    fn sort_by_name_is_stable_for_equal_names() {
        let platform = platform();
        // 同名（不区分大小写）的两个元素应保持插入顺序
        let mut items = vec![("a", 1), ("A", 2), ("b", 3)];
        sort_by_name(&mut items, |item| item.0, &platform);
        assert_eq!(items, vec![("a", 1), ("A", 2), ("b", 3)]);

        let mut items = vec![("b", 1), ("a", 2), ("B", 3)];
        sort_by_name(&mut items, |item| item.0, &platform);
        assert_eq!(items, vec![("a", 2), ("b", 1), ("B", 3)]);
    }

    #[test]
    fn empty_slice_sorts_trivially() {
        let platform = platform();
        let mut items: Vec<&str> = Vec::new();
        sort_by_name(&mut items, |n| n, &platform);
        assert!(items.is_empty());
    }

    #[test]
    fn pinned_items_come_first_and_the_rest_by_name() {
        let platform = platform();
        struct Row {
            name: &'static str,
            in_tabs: bool,
        }
        let mut rows = vec![
            Row {
                name: "zeta",
                in_tabs: false,
            },
            Row {
                name: "alpha",
                in_tabs: true,
            },
            Row {
                name: "beta",
                in_tabs: false,
            },
            Row {
                name: "ccc",
                in_tabs: true,
            },
        ];
        sort_pinned_first(&mut rows, |row| row.in_tabs, |row| row.name, &platform);
        let order: Vec<&str> = rows.iter().map(|row| row.name).collect();
        // 已加入分页的在前（组内按名称），其余按名称跟在后面
        assert_eq!(order, vec!["alpha", "ccc", "beta", "zeta"]);
    }

    #[test]
    fn pinned_false_when_none_is_pinned() {
        let platform = platform();
        let mut names = vec!["b", "a"];
        sort_pinned_first(&mut names, |_| false, |n| n, &platform);
        assert_eq!(names, vec!["a", "b"]);

        // 全部 pinned 时分组失效，退化为纯名称排序
        let mut names = vec!["b", "a"];
        sort_pinned_first(&mut names, |_| true, |n| n, &platform);
        assert_eq!(names, vec!["a", "b"]);
    }
}
