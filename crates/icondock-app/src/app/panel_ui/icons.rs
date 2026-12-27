//! 图标内存缓存（方案 6.4 的内存部分；磁盘缓存明确不做）。
//!
//! 键是"目标标识 + 物理像素尺寸 + 变体"，变体是用户自定义图标的路径（默认为空）。
//! 容量上限之内直接放，满了按插入顺序驱逐最旧的（不做访问提升，界面条目集合
//! 每次刷新都会重新请求，被驱逐的自然会再回来）。与提取请求的去重（pending）也在这里。

use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};

use icondock_core::model::Target;

use slint::Image;

/// 缓存容量上限（条数）。三档图标 x 数百条目标远够用，主要是防失控。
pub const CACHE_CAP: usize = 2048;
/// 同时进行的图标提取上限。
pub const MAX_INFLIGHT: usize = 4;

/// 图标缓存键。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IconKey {
    /// 目标标识（`Target::identity_key()`）
    pub identity: String,
    /// 物理像素边长（图标档位 x 显示器缩放）
    pub size: u32,
    /// 自定义图标路径；用目标自带图标时为空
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

/// 按目标与物理像素尺寸构造图标键：变体取目标显示设置里的自定义图标路径，
/// 没有就空串（用目标自带图标）。网格、搜索、添加窗口共用这一条规则，
/// 变体语义在哪处分了叉，同一目标就会吃两份缓存、重复发起提取。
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
    /// 插入顺序，驱逐时从头取
    order: VecDeque<IconKey>,
    /// 已发起提取、尚未回来的键
    pending: HashSet<IconKey>,
    cap: usize,
}

impl IconCache {
    pub fn new() -> Self {
        Self::with_cap(CACHE_CAP)
    }

    /// 指定容量的缓存（测试用小容量）。
    pub fn with_cap(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            ..Default::default()
        }
    }

    /// 命中返回图标。未命中返回 `None`，调用方决定是否发起提取。
    pub fn get(&self, key: &IconKey) -> Option<&Image> {
        self.map.get(key)
    }

    /// 放入一张图标并从 pending 里移除。容量满时驱逐最旧的条目
    /// （被驱逐键的 pending 记录一并清掉，下次刷新会重新请求）。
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

    /// 标记一次提取请求已发出。已在缓存或已在途时返回 false（不该重复请求）。
    pub fn mark_pending(&mut self, key: &IconKey) -> bool {
        if self.map.contains_key(key) || self.pending.contains(key) {
            return false;
        }
        self.pending.insert(key.clone());
        true
    }

    /// 提取结束（无论成败）都要调用，腾出并发名额。
    pub fn finish_pending(&mut self, key: &IconKey) {
        self.pending.remove(key);
    }

    /// 该键是否在途。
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

        // 完成后放回缓存，pending 清掉
        cache.insert(k.clone(), Image::default());
        assert!(!cache.is_pending(&k), "insert 应当顺手清 pending");
        cache.finish_pending(&k);
        assert!(cache.get(&k).is_some());

        // 没配图标的键走一遍流程
        let miss = key("t-2", 64);
        assert!(cache.mark_pending(&miss));
        cache.finish_pending(&miss);
        assert!(cache.get(&miss).is_none());
        // 失败后再发起是允许的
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

        // 覆盖写入不产生驱逐、不增长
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
        // c 的图标回来了，挤掉 a
        cache.insert(c.clone(), Image::default());
        assert_eq!(cache.map.len(), 2);
        assert!(!cache.is_pending(&c));
    }
}
