//! 拖边框改宽度时，列数不变就不重建行模型，列数变了才重建。
//! 判据：往格子里塞个标记，重建走 `set_vec` 全量替换会把标记冲掉。

use std::rc::Rc;

use icondock_core::model::Settings;
use slint::{Model, ModelRc, VecModel};

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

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
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(8), &Settings::default(), &[]);

    let (_, cells) = first_row_shape();
    assert_eq!(cells, 8, "基准应是 8 列");
    mark_first_cell();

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

    app.invoke_grid_width_changed(360.0);
    let (name, cells) = first_row_shape();
    assert_eq!(cells, 4, "360 宽 64 档应是 4 列");
    assert_ne!(name, "标记", "列数变化必须重建行模型（标记应被冲掉）");
}
