//! 名称排序：按平台比较规则（拼音序、不区分大小写）稳定排序。

use crate::platform::Platform;

pub fn sort_by_name<T>(items: &mut [T], name_of: impl Fn(&T) -> &str, platform: &dyn Platform) {
    items.sort_by(|a, b| platform.compare_names(name_of(a), name_of(b)));
}

/// 已加入分页的排前面，其余按名称排序；搜索结果用这个。
pub fn sort_pinned_first<T>(
    items: &mut [T],
    pinned_of: impl Fn(&T) -> bool,
    name_of: impl Fn(&T) -> &str,
    platform: &dyn Platform,
) {
    items.sort_by(|a, b| {
        // 反过来比较布尔值，让 true（已加入分页）排在前面
        let pinned = pinned_of(b).cmp(&pinned_of(a));
        pinned.then_with(|| platform.compare_names(name_of(a), name_of(b)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};

    fn platform() -> FakePlatform {
        FakePlatform::new(FakeState::default())
    }

    #[test]
    fn sort_by_name_uses_the_platform_comparison() {
        let platform = platform();
        let mut names = vec!["计算器", "browser", "Airport", "7-Zip", "airport"];
        sort_by_name(&mut names, |n| n, &platform);
        assert_eq!(
            names,
            vec!["7-Zip", "Airport", "airport", "browser", "计算器"]
        );
    }

    #[test]
    fn sort_by_name_is_stable_for_equal_names() {
        let platform = platform();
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
        assert_eq!(order, vec!["alpha", "ccc", "beta", "zeta"]);
    }

    #[test]
    fn pinned_false_when_none_is_pinned() {
        let platform = platform();
        let mut names = vec!["b", "a"];
        sort_pinned_first(&mut names, |_| false, |n| n, &platform);
        assert_eq!(names, vec!["a", "b"]);

        let mut names = vec!["b", "a"];
        sort_pinned_first(&mut names, |_| true, |n| n, &platform);
        assert_eq!(names, vec!["a", "b"]);
    }
}
