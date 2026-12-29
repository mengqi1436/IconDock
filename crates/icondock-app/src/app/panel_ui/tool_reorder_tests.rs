//! 系统工具分页的显示顺序就是 `Settings::enabled_tools` 向量顺序，拖动改它并落盘
//! （普通分页改的是布局条目顺序）。这里只锁数据与落盘，图标画面另有快照测试覆盖。

use icondock_core::model::{Settings, SystemTool};
use icondock_core::storage;
use slint::Model;

use super::actions::system_entry_id;
use super::grid;
use super::snapshots::{build_panel, install_platform, show_window, PANEL_HEIGHT, PANEL_WIDTH};
use super::test_support::layout_with;

fn visible_names() -> Vec<String> {
    super::dispatch(|st| {
        let mut names = Vec::new();
        for r in 0..st.rows_model.row_count() {
            let Some(row) = st.rows_model.row_data(r) else {
                continue;
            };
            for cell in row.cells.iter() {
                names.push(cell.name.to_string());
            }
        }
        names
    })
    .expect("面板应当已初始化")
}

/// 把"重启"条目拖到第 0 格（直接走拖动回调：落点给第 0 格的中心，
/// 与 `grid::drop_index` 的输入同源，8 列 64 档下第 0 格中心是 (52, 104)）。
fn drag_reboot_to_first_cell() {
    let entry_id = system_entry_id(SystemTool::Reboot);
    super::dispatch(|st| {
        st.entry_drag_move(&entry_id, 52.0, 104.0);
        st.entry_drop(&entry_id);
    })
    .expect("面板应当已初始化");
}

const DEFAULT_ORDER: [&str; 9] = [
    "此电脑",
    "回收站",
    "设置",
    "控制面板",
    "任务管理器",
    "锁定",
    "睡眠",
    "关机",
    "重启",
];

const EXPECTED: [&str; 9] = [
    "重启",
    "此电脑",
    "回收站",
    "设置",
    "控制面板",
    "任务管理器",
    "锁定",
    "睡眠",
    "关机",
];

#[test]
fn 系统分页拖动工具后行模型与设置同步改变() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, windows, _) = build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    assert_eq!(visible_names(), DEFAULT_ORDER, "拖动前应当是默认顺序");

    drag_reboot_to_first_cell();

    assert_eq!(visible_names(), EXPECTED, "松手后重启应当停在第 0 格");
    let settings_order =
        super::dispatch(|st| st.settings.enabled_tools.clone()).expect("面板应当已初始化");
    assert_eq!(settings_order.len(), 9, "拖动不改勾选集合");
    assert_eq!(
        settings_order,
        [
            SystemTool::Reboot,
            SystemTool::ThisPc,
            SystemTool::RecycleBin,
            SystemTool::Settings,
            SystemTool::ControlPanel,
            SystemTool::TaskManager,
            SystemTool::Lock,
            SystemTool::Sleep,
            SystemTool::Shutdown,
        ],
        "设置里的 enabled_tools 应当跟着变成新顺序"
    );
}

#[test]
fn 系统分页拖动后的顺序写进设置文件() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    {
        let (app, windows, _) = build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        drag_reboot_to_first_cell();
        drop(app);
    }

    let settings = storage::load_settings(dir.path())
        .expect("读回设置不应失败")
        .into_value();
    assert_eq!(
        settings.enabled_tools[0],
        SystemTool::Reboot,
        "落盘的 enabled_tools 应当是新顺序"
    );
}

#[test]
fn 重启后系统分页保持拖动过的顺序() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    {
        let (app, windows, _) = build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        drag_reboot_to_first_cell();
        drop(app);
    }

    let layout = storage::load_layout(dir.path())
        .expect("读回布局不应失败")
        .into_value();
    let settings = storage::load_settings(dir.path())
        .expect("读回设置不应失败")
        .into_value();
    let (_app, _windows, _) = build_panel(dir.path(), &layout, &settings, &[]);
    assert_eq!(
        visible_names(),
        EXPECTED,
        "重启之后系统分页应当保持拖动过的顺序"
    );
}

#[test]
fn 普通分页的拖动照旧改布局并落盘() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let layout = layout_with(3);
    let tab_id = layout.tabs[0].id.clone();
    let before = layout.tabs[0].entries.clone();
    {
        let (_app, _windows, _) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
        super::dispatch(|st| {
            st.select_tab(1);
            let first = st.layout.tabs[0].entries[0].clone();
            // 第三格中心（列 2：起点 20 加两格 80，中心 220），与 grid.rs 的落点测试同一坐标
            st.entry_drag_move(&first, 220.0, grid::TAB_BAR_H + grid::GRID_PAD + 32.0);
            st.entry_drop(&first);
        })
        .expect("面板应当已初始化");
    }

    let reloaded = storage::load_layout(dir.path())
        .expect("读布局不应失败")
        .into_value();
    let tab = reloaded
        .tabs
        .iter()
        .find(|t| t.id == tab_id)
        .expect("分页应当还在");
    let mut expected = before.clone();
    let first = expected.remove(0);
    expected.insert(2.min(expected.len()), first);
    assert_eq!(tab.entries, expected, "普通分页的拖动语义应当不变");

    let reloaded_settings = storage::load_settings(dir.path())
        .expect("读设置不应失败")
        .into_value();
    assert_eq!(
        reloaded_settings.enabled_tools,
        Settings::default().enabled_tools,
        "普通分页的拖动不该碰系统工具的勾选集与顺序"
    );
}
