//! 图标名额（`MAX_INFLIGHT`）占满时请求进队列，腾出名额后自动补发；过期档位的键出队即弃。
//! 测试进程没有事件循环，后台提取的回传到不了主线程，必须手动调 `icon_arrived` 模拟到达。

use icondock_core::model::Settings;
use icondock_core::platform::RgbaIcon;
use slint::Model;

use super::icons::{IconCache, IconKey, MAX_INFLIGHT};
use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;
use super::{dispatch, UiState};

/// 搭一个 12 条目的用户分页，清掉 attach 残留的图标队列后做一次干净刷新，刷新后恰好占满名额。
/// 清场办法：先把档位翻倍再刷新，旧档位残留键在补发时因过期被丢弃，新键手动喂到达消化完；
/// 最后恢复档位刷新，在途的正好就是本分页首批 4 个。
fn setup_panel() -> (crate::App, tempfile::TempDir) {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(12), &Settings::default(), &[]);
    app.invoke_tab_selected(1);
    dispatch(|st| {
        st.window_scale = 2.0;
        st.icon_cache = IconCache::new();
        st.icon_failed.clear();
        st.icon_inflight = 0;
        st.refresh_rows();
    });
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
    dispatch(|st| {
        st.window_scale = 1.0;
        st.refresh_rows();
    });
    (app, dir)
}

fn pending_keys(st: &UiState) -> Vec<IconKey> {
    let size = st.phys_icon_size();
    st.identity_cells
        .keys()
        .map(|identity| IconKey::new(identity.clone(), size, ""))
        .filter(|key| st.icon_cache.is_pending(key))
        .collect()
}

fn red_icon() -> Option<RgbaIcon> {
    Some(RgbaIcon::new(1, 1, vec![255, 0, 0, 255]))
}

#[test]
fn 名额满的图标在到达后自动补发() {
    let (_app, _dir) = setup_panel();

    let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
    assert_eq!(inflight, MAX_INFLIGHT, "刷新后名额应当占满（上限 4）");

    // 只喂到达、不再调 refresh_rows，名额腾出后必须靠补发推进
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

    let keys = dispatch(|st| pending_keys(st)).expect("状态应已就绪");
    assert_eq!(keys.len(), MAX_INFLIGHT, "在途的应当是首批发起的 4 个");
    dispatch(|st| st.window_scale = 2.0);

    for key in keys {
        dispatch(|st| st.icon_arrived(key, Ok(red_icon())));
    }
    let inflight = dispatch(|st| st.icon_inflight).expect("状态应已就绪");
    assert_eq!(inflight, 0, "过期档位的键不该被补发发起，名额应当归零");
}
