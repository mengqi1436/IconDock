//! 文件对话框的模态循环里点托盘，唤出钩子会在状态借用被占时被同步调到。
//!
//! 真实场景：`dispatch` 持借用期间 `pick_file` 的 `dialog.Show` 进模态消息循环，
//! 托盘消息在 `WM_LBUTTONUP` 里同步调 `clicked`，沿 `panel::show` 走到 `panel_shown`，
//! 第二次 `borrow_mut` 就 panic。测试用 `dispatch(|_st| panel_shown())` 构造同样的
//! 重入，不依赖模态循环的语义。

use icondock_core::model::Settings;
use slint::{ComponentHandle, Model};

use super::snapshots::{build_panel, install_platform};
use super::test_support::{give_monitor_and_cursor, layout_with};
use super::{dispatch, panel_shown};
use crate::app::ShowSource;
use crate::geometry::JsonGeometryStore;
use crate::panel::show;

/// 读行模型：行数、状态里的列数、各行条目总数、当前分页条目数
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
    // 切到用户分页，条目数才能断言
    app.invoke_tab_selected(1);
    // 给假平台一块显示器与光标位置，panel::show 才走得通
    give_monitor_and_cursor(&platform);
    let store = JsonGeometryStore::new(dir.path());

    // 托盘左键唤出：show 末尾调 panel_shown，此时没有借用占用，刷新照常走
    show(&app, platform.as_ref(), &store, ShowSource::Tray);
    assert!(app.window().is_visible(), "唤出后窗口应当可见");

    // 重入构造：dispatch 持借用期间来了唤出（文件对话框模态循环里点托盘的等价物）。
    // 修复前这里是第二次 borrow_mut，直接 panic
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch(|_st| panel_shown());
    }));
    assert!(caught.is_ok(), "借用被占时唤出钩子应当跳过刷新而不是 panic");
    assert!(app.window().is_visible(), "跳过刷新后窗口应当仍然可见");

    // 借用之外再唤出一次：状态应当完好，刷新照常走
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
