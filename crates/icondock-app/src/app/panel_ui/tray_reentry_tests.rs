//! `dispatch` 持借用期间打开文件对话框进模态循环，此时点托盘会经窗口过程同步调到 `panel_shown`，
//! 再借 `borrow_mut` 就会 panic。用 `dispatch(|_st| panel_shown())` 直接构造这种重入。

use icondock_core::model::Settings;
use slint::{ComponentHandle, Model};

use super::snapshots::{build_panel, install_platform};
use super::test_support::{give_monitor_and_cursor, layout_with};
use super::{dispatch, panel_shown};
use crate::app::ShowSource;
use crate::geometry::JsonGeometryStore;
use crate::panel::show;

fn row_stats() -> (usize, usize, usize, usize) {
    dispatch(|st| {
        let mut cell_total = 0;
        for r in 0..st.rows_model.row_count() {
            cell_total += st
                .rows_model
                .row_data(r)
                .map(|row| row.cells.row_count())
                .unwrap_or(0);
        }
        (
            st.rows_model.row_count(),
            st.cols,
            cell_total,
            st.identity_cells.len(),
        )
    })
    .expect("状态应已就绪")
}

#[test]
fn 借用被占时唤出钩子跳过而不崩溃() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    app.invoke_tab_selected(1);
    give_monitor_and_cursor(&platform);
    let store = JsonGeometryStore::new(dir.path());

    show(&app, platform.as_ref(), &store, ShowSource::Tray);
    assert!(app.window().is_visible(), "唤出后窗口应当可见");

    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch(|_st| panel_shown());
    }));
    assert!(caught.is_ok(), "借用被占时唤出钩子应当跳过刷新而不是 panic");
    assert!(app.window().is_visible(), "跳过刷新后窗口应当仍然可见");

    panel_shown();
    let (rows, cols, cell_total, identity) = row_stats();
    assert_eq!(identity, 3, "当前分页应当还是 3 个条目");
    assert_eq!(cell_total, 3, "行模型里的条目总数应当与条目数相符");
    assert_eq!(
        rows,
        3_usize.div_ceil(cols),
        "行数应当与条目数按列数取整相符"
    );
}
