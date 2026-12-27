//! 图标名额满时排队、到达后补发的行为测试。
//!
//! 缺陷：`icon_or_request` 在名额满（`MAX_INFLIGHT` = 4）时直接丢弃请求，
//! `icon_arrived` 腾出名额后只分发不补发，一次刷新只能推进 4 张图标。修复后
//! 名额满的请求进队列，每个到达腾出的名额随即从队列补发；过期档位（键里的
//! 尺寸不等于当前档位）的键出队即弃。
//!
//! 测试进程没有事件循环，`spawn_icon` 的后台回传到不了主线程，到达要手动调
//! `icon_arrived`。测试代码不引用队列字段本身，修复前后都能编译，红绿只由
//! 行为决定。

use icondock_core::model::Settings;
use icondock_core::platform::RgbaIcon;
use slint::Model;

use super::icons::{IconCache, IconKey, MAX_INFLIGHT};
use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;
use super::{dispatch, UiState};

/// 搭一个 12 条目的面板，切到用户分页，把状态回到「一张图标都没有、队列是空的」
/// 再做一次正式刷新。刷新应当恰好占满名额。
///
/// attach 的初始刷新会给系统分页的图标发起提取，名额满的进队列；这些残留键不属于
/// 本分页，测试取不到它们的到达，会一直占着名额。清场分两步：先把档位翻倍再刷新
/// 并逐轮到达——旧档位的残留键在补发时按「过期档位出队即弃」被丢弃，本分页的新键
/// 正常消化到队空名额归零；随后恢复档位做正式刷新，此时队列是空的，在途恰好是
/// 本分页的首批 4 个。
fn setup_panel() -> (crate::App, tempfile::TempDir) {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(12), &Settings::default(), &[]);
    app.invoke_tab_selected(1);
    // 清空缓存并翻倍档位：旧档位的排队残留全部过期
    dispatch(|st| {
        st.window_scale = 2.0;
        st.icon_cache = IconCache::new();
        st.icon_failed.clear();
        st.icon_inflight = 0;
        st.refresh_rows();
    });
    // 到达清场：消化本分页的新键，旧档位残留出队即弃
    let mut rounds = 0;
    loop {
        let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
        if inflight == 0 {
            break;
        }
        rounds += 1;
        assert!(rounds <= 8, "清场不该超过 8 轮（12 键 / 每轮腾 4 个名额）");
        let keys = dispatch(|st| pending_keys(st)).expect("状态应已就绪");
        assert!(!keys.is_empty(), "清场时名额未归零应当有在途的键");
        dispatch(|st| {
            for key in keys {
                st.icon_arrived(key, Ok(red_icon()));
            }
        });
    }
    // 恢复档位，做一次队列已空的正式刷新
    dispatch(|st| {
        st.window_scale = 1.0;
        st.refresh_rows();
    });
    (app, dir)
}

/// 当前分页里处于在途的键（`identity_cells` 的键配当前物理尺寸，变体为空）。
fn pending_keys(st: &UiState) -> Vec<IconKey> {
    let size = st.phys_icon_size();
    st.identity_cells
        .keys()
        .map(|identity| IconKey::new(identity.clone(), size, ""))
        .filter(|key| st.icon_cache.is_pending(key))
        .collect()
}

/// 一张 1x1 红色图标，当作提取成功的结果。
fn red_icon() -> Option<RgbaIcon> {
    Some(RgbaIcon::new(1, 1, vec![255, 0, 0, 255]))
}

#[test]
fn 名额满的图标在到达后自动补发() {
    let (_app, _dir) = setup_panel();

    let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
    assert_eq!(inflight, MAX_INFLIGHT, "刷新后名额应当占满（上限 4）");

    // 让在途的逐个到达；名额腾出后应当自动从队列补发，全程不再 refresh_rows
    let mut rounds = 0;
    loop {
        let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
        if inflight == 0 {
            break;
        }
        rounds += 1;
        assert!(
            rounds <= 4,
            "补发不该超过 4 轮（12 键 / 每轮腾 4 个名额 = 3 轮）"
        );
        let keys = dispatch(|st| pending_keys(st)).expect("状态应已就绪");
        assert!(!keys.is_empty(), "名额未归零时应当有在途的键");
        dispatch(|st| {
            for key in keys {
                st.icon_arrived(key, Ok(red_icon()));
            }
        });
    }

    // 12 个键全部进缓存：不补发的话只有首批 4 个，其余的到达后被丢弃
    let (cached, total) = dispatch(|st| {
        let size = st.phys_icon_size();
        let keys: Vec<IconKey> = st
            .identity_cells
            .keys()
            .map(|identity| IconKey::new(identity.clone(), size, ""))
            .collect();
        let cached = keys
            .iter()
            .filter(|key| st.icon_cache.get(key).is_some())
            .count();
        (cached, keys.len())
    })
    .expect("状态应已就绪");
    assert_eq!(total, 12, "当前分页应当有 12 个条目");
    assert_eq!(cached, 12, "到达后补发应当把 12 个键全部送进缓存");

    // 行模型里每个有条目的格子都拿到了图标
    let 无图格子 = dispatch(|st| {
        let mut bad = 0;
        for r in 0..st.rows_model.row_count() {
            let Some(row) = st.rows_model.row_data(r) else {
                continue;
            };
            for c in 0..row.cells.row_count() {
                if let Some(cell) = row.cells.row_data(c) {
                    if !cell.entry_id.is_empty() && !cell.has_icon {
                        bad += 1;
                    }
                }
            }
        }
        bad
    })
    .expect("状态应已就绪");
    assert_eq!(无图格子, 0, "行模型里每个有条目的格子都应当拿到图标");
}

#[test]
fn 补发丢弃过期档位的键() {
    let (_app, _dir) = setup_panel();

    let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
    assert_eq!(inflight, MAX_INFLIGHT, "刷新后名额应当占满（上限 4）");

    // 先取在途的键（旧档位尺寸），再把档位翻倍：队列里的键全部过期
    let keys = dispatch(|st| pending_keys(st)).expect("状态应已就绪");
    assert_eq!(keys.len(), MAX_INFLIGHT, "在途的应当是首批发起的 4 个");
    dispatch(|st| st.window_scale = 2.0);

    // 逐个到达：每个到达腾出的名额去消化队列，过期的键出队即弃，不该发起
    for key in keys {
        dispatch(|st| st.icon_arrived(key, Ok(red_icon())));
    }
    let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
    assert_eq!(inflight, 0, "过期档位的键不该被补发发起，名额应当归零");
}
