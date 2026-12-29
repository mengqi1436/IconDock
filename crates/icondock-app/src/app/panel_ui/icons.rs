//! 图标内存缓存与提取请求去重（不做磁盘缓存）。
//!
//! 键由目标标识、像素尺寸和自定义图标路径组成。满了按插入顺序淘汰最旧的，
//! 被挤掉的图标在界面下次刷新时会重新请求。

use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};

use icondock_core::model::Target;

use slint::Image;

/// 缓存条数上限，防止无限增长。
pub const CACHE_CAP: usize = 2048;
/// 同时进行的图标提取上限。
pub const MAX_INFLIGHT: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IconKey {
    /// 目标标识（`Target::identity_key()`）
    pub identity: String,
    /// 像素边长（图标档位乘显示器缩放）
    pub size: u32,
    /// 自定义图标路径；用自带图标时为空
    pub variant: String,
}

impl IconKey {
    pub fn new(identity: impl Into<String>, size: u32, variant: impl Into<String>) -> Self {
        Self {
            identity: identity.into(),
            size,
            variant: variant.into(),
        }
    }
}

/// 网格、搜索、添加窗口共用这一条键规则；哪处变体规则不一样，同一目标就会重复提取、存两份缓存。
pub(super) fn icon_key_for(target: &Target, size: u32) -> IconKey {
    let variant = target
        .display()
        .and_then(|d| d.icon.clone())
        .unwrap_or_default();
    IconKey::new(target.identity_key(), size, variant)
}

#[derive(Debug, Default)]
pub struct IconCache {
    map: HashMap<IconKey, Image>,
    /// 插入顺序，满了从头淘汰
    order: VecDeque<IconKey>,
    /// 已发出、还没回来的提取请求
    pending: HashSet<IconKey>,
    cap: usize,
}

impl IconCache {
    pub fn new() -> Self {
        Self::with_cap(CACHE_CAP)
    }

    pub fn with_cap(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            ..Default::default()
        }
    }

    pub fn get(&self, key: &IconKey) -> Option<&Image> {
        self.map.get(key)
    }

    /// 放入图标并清掉它的在途标记；满了淘汰最旧条目。
    pub fn insert(&mut self, key: IconKey, image: Image) {
        self.pending.remove(&key);
        if self.map.contains_key(&key) {
            self.map.insert(key.clone(), image);
            return;
        }
        while self.map.len() >= self.cap {
            let Some(evicted) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&evicted);
            self.pending.remove(&evicted);
        }
        self.map.insert(key.clone(), image);
        self.order.push_back(key);
    }

    /// 登记提取请求；已缓存或已在途时返回 false，避免重复请求。
    pub fn mark_pending(&mut self, key: &IconKey) -> bool {
        if self.map.contains_key(key) || self.pending.contains(key) {
            return false;
        }
        self.pending.insert(key.clone());
        true
    }

    /// 提取结束（无论成败）清除在途标记，之后允许重试。
    pub fn finish_pending(&mut self, key: &IconKey) {
        self.pending.remove(key);
    }

    pub fn is_pending(&self, key: &IconKey) -> bool {
        self.pending.contains(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, size: u32) -> IconKey {
        IconKey::new(id, size, "")
    }

    #[test]
    fn 键区分目标尺寸与变体() {
        let a = key("t-1", 64);
        let b = key("t-1", 96);
        let c = IconKey::new("t-1", 64, "C:\\alt.png");
        assert_ne!(a, b, "尺寸不同是不同的键，档位或缩放变化时重新提取");
        assert_ne!(a, c, "自定义图标是不同的变体");
        assert_eq!(a, IconKey::new("t-1", 64, ""));
    }

    #[test]
    fn 命中去重与完成腾名额() {
        let mut cache = IconCache::with_cap(8);
        let k = key("t-1", 64);
        assert!(cache.mark_pending(&k), "第一次请求应当被受理");
        assert!(!cache.mark_pending(&k), "在途时不重复请求");
        assert!(cache.is_pending(&k));

        cache.insert(k.clone(), Image::default());
        assert!(!cache.is_pending(&k), "insert 应当顺手清 pending");
        cache.finish_pending(&k);
        assert!(cache.get(&k).is_some());

        let miss = key("t-2", 64);
        assert!(cache.mark_pending(&miss));
        cache.finish_pending(&miss);
        assert!(cache.get(&miss).is_none());
        assert!(cache.mark_pending(&miss));
    }

    #[test]
    fn 容量满时按插入顺序驱逐() {
        let mut cache = IconCache::with_cap(3);
        for id in ["a", "b", "c"] {
            cache.insert(key(id, 64), Image::default());
        }
        assert_eq!(cache.map.len(), 3);

        cache.insert(key("d", 64), Image::default());
        assert_eq!(cache.map.len(), 3, "容量不超上限");
        assert!(cache.get(&key("a", 64)).is_none(), "最旧的 a 被驱逐");
        assert!(cache.get(&key("b", 64)).is_some());
        assert!(cache.get(&key("d", 64)).is_some());

        cache.insert(key("d", 64), Image::default());
        assert_eq!(cache.map.len(), 3);
    }

    #[test]
    fn 驱逐会清掉在途标记以便重新请求() {
        let mut cache = IconCache::with_cap(2);
        cache.insert(key("a", 64), Image::default());
        cache.insert(key("b", 64), Image::default());
        let c = key("c", 64);
        assert!(cache.mark_pending(&c));
        cache.insert(c.clone(), Image::default());
        assert_eq!(cache.map.len(), 2);
        assert!(!cache.is_pending(&c));
    }
}
