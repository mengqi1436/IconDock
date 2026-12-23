//! 版本比较。
//!
//! 只做更新检查够用的简化版语义化版本：`[v]主.次.修订[-预发布后缀]`。
//! 数字段逐个比较，位数不同时缺的按 0 补齐（`0.10.0` 大于 `0.9.0`）；
//! 数字全部相同时，带预发布后缀的小于不带后缀的（`1.2.0` 大于 `1.2.0-beta`）。

/// 比较 `candidate` 与 `current`：candidate 更新时返回 true。
/// 任一版本无法解析返回 false（宁可少更新，也不按错误数据去替换程序）。
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!(
        compare(candidate, current),
        Some(std::cmp::Ordering::Greater)
    )
}

/// 完整比较。返回 None 表示解析失败。
pub fn compare(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;

    let (numbers_a, suffix_a) = parse(a)?;
    let (numbers_b, suffix_b) = parse(b)?;

    let len = numbers_a.len().max(numbers_b.len());
    for index in 0..len {
        // 缺失的段按 0 补齐，保证 0.10 > 0.9、1.0 > 1.0.0 之外的位数差异也能比
        let left = numbers_a.get(index).copied().unwrap_or(0);
        let right = numbers_b.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => continue,
            other => return Some(other),
        }
    }
    match (&suffix_a, &suffix_b) {
        (None, None) => Some(Ordering::Equal),
        // 数字相同时：正式版 > 预发布版
        (Some(_), None) => Some(Ordering::Less),
        (None, Some(_)) => Some(Ordering::Greater),
        // 两边都是预发布版，按后缀字典序（beta < rc）
        (Some(x), Some(y)) => Some(x.cmp(y)),
    }
}

/// 解析 `[v]数字[.数字...][-后缀]`。段必须全是 ASCII 数字；解析失败返回 None。
fn parse(version: &str) -> Option<(Vec<u64>, Option<String>)> {
    let text = version.trim();
    let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
    let (numbers_part, suffix) = match text.split_once('-') {
        Some((numbers, suffix)) => (numbers, Some(suffix.to_string())),
        None => (text, None),
    };
    let mut numbers = Vec::new();
    for segment in numbers_part.split('.') {
        if segment.is_empty() || !segment.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        // parse 对超长数字返回 None，直接按解析失败处理
        numbers.push(segment.parse::<u64>().ok()?);
    }
    if numbers.is_empty() {
        return None;
    }
    Some((numbers, suffix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::{Equal, Greater, Less};

    #[test]
    fn 基本比较() {
        assert!(is_newer("1.2.0", "1.1.2"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.1.2", "1.2.0"));
        assert!(!is_newer("1.2.0", "1.2.0"));
    }

    #[test]
    fn 位数不同按零补齐() {
        assert_eq!(compare("0.10.0", "0.9.0"), Some(Greater));
        assert_eq!(compare("0.9.0", "0.10.0"), Some(Less));
        assert_eq!(compare("1.0", "1.0.0"), Some(Equal));
        assert_eq!(compare("1.0.0.1", "1.0.0"), Some(Greater));
    }

    #[test]
    fn 预发布后缀() {
        assert!(!is_newer("1.2.0-beta", "1.2.0"));
        assert!(is_newer("1.2.0", "1.2.0-beta"));
        assert!(is_newer("1.2.0-rc", "1.2.0-beta"));
        assert!(is_newer("1.2.1-beta", "1.2.0"));
    }

    #[test]
    fn 前缀与空白() {
        assert_eq!(compare("v1.2.0", "1.2.0"), Some(Equal));
        assert!(is_newer(" v1.3.0 ", "v1.2.0"));
    }

    #[test]
    fn 非法版本解析失败() {
        assert_eq!(compare("abc", "1.0.0"), None);
        assert_eq!(compare("1..0", "1.0.0"), None);
        assert_eq!(compare("1.x.0", "1.0.0"), None);
        assert!(!is_newer("abc", "0.1.0"));
    }
}
