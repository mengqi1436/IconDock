//! 拖边框（`grid-width-changed` 回调）的两个行为：
//! 1. 列数不变的宽度变化不得重建行模型；
//! 2. 列数变化时必须重建。
//!
//! 观察方式：在某一格里放一个手改的标记。重建是 `set_vec` 全量替换，标记必然
//! 被冲掉；标记还在就是没有重建。

use std::rc::Rc;

use icondock_core::model::Settings;
use slint::{Model, ModelRc, VecModel};

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

/// 把第 0 行第 0 格的名称改成标记（重建即丢）。
fn mark_first_cell() {
    super::dispatch(|st| {
        let Some(mut row) = st.rows_model.row_data(0) else {
            panic!("第 0 行应当存在");
        };
        let mut cells: Vec<crate::UiEntry> = row.cells.iter().collect();
        cells[0].name = "标记".into();
        row.cells = ModelRc::from(Rc::new(VecModel::from(cells)));
        st.rows_model.set_row_data(0, row);
    })
    .expect("状态应当已初始化");
}

/// 读第 0 行第 0 格的名称与这一行的格子数。
fn first_row_shape() -> (String, usize) {
    super::dispatch(|st| {
        st.rows_model.row_data(0).map(|row| {
            let name = row
                .cells
                .iter()
                .next()
                .map(|c| c.name.to_string())
                .unwrap_or_default();
            (name, row.cells.row_count())
        })
    })
    .expect("状态应当已初始化")
    .expect("第 0 行应当存在")
}

#[test]
fn 列数不变的宽度变化不重建行模型() {
    // attach 后的当前分页是系统工具分页（第 0 格是"此电脑"）：
    // refresh_rows 是否重建与分页内容无关，这里只观察 set_vec 有没有发生
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(8), &Settings::default(), &[]);

    // 基准：720 宽、64 像素档是 8 列，第 0 行 8 格
    let (_, cells) = first_row_shape();
    assert_eq!(cells, 8, "基准应是 8 列");
    mark_first_cell();

    // 700 宽仍放得下 8 列：行模型不得重建，标记必须还在
    app.invoke_grid_width_changed(700.0);
    let (name, _) = first_row_shape();
    assert_eq!(
        name, "标记",
        "列数不变的宽度变化不得重建行模型（标记被重建冲掉了）"
    );
}

#[test]
fn 列数变化时行模型要重建() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(8), &Settings::default(), &[]);

    let (_, cells) = first_row_shape();
    assert_eq!(cells, 8, "基准应是 8 列");
    mark_first_cell();

    // 360 宽只放得下 4 列：行模型必须按新列数重建，标记被冲掉
    app.invoke_grid_width_changed(360.0);
    let (name, cells) = first_row_shape();
    assert_eq!(cells, 4, "360 宽 64 档应是 4 列");
    assert_ne!(name, "标记", "列数变化必须重建行模型（标记应被冲掉）");
}
