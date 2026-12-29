//! 三个「新建分页」入口（加号、标签右键菜单、空白右键菜单）都不能受上次菜单上下文（`menu_ctx`）影响。

use icondock_core::model::Settings;
use slint::Model;

use super::menus::action;
use super::snapshots::{build_panel, install_platform, show_window, PANEL_HEIGHT, PANEL_WIDTH};
use super::test_support::layout_with;
use super::App;

fn assert_created_and_selected(app: &App, tabs_before: usize) {
    assert_eq!(
        app.get_tabs().row_count(),
        tabs_before + 1,
        "应当新建了一个用户分页"
    );
    assert_eq!(
        app.get_current_tab(),
        tabs_before as i32,
        "当前选中项应当切到末尾的新分页"
    );
    let new_tab = app
        .get_tabs()
        .row_data(tabs_before)
        .expect("新分页应当出现在标签模型末尾");
    assert!(!new_tab.is_system, "新分页不应当是系统工具标签");
    assert!(!new_tab.id.is_empty(), "新分页应当有非空 id");
    assert_eq!(
        app.get_rows().row_count(),
        0,
        "新分页是空的，行模型应当已刷新清空"
    );
}

#[test]
fn 右键条目与标签后点加号仍新建分页并切到该页() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let layout = layout_with(2);
    let entry_id = layout.tabs[0].entries[0].clone();
    let (app, windows, _) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    let tabs_before = app.get_tabs().row_count();
    assert_eq!(tabs_before, 2, "初始为系统工具 + 1 个用户分页");

    app.invoke_entry_menu_requested(entry_id.clone().into());
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);

    let tabs_before = app.get_tabs().row_count();
    app.invoke_entry_menu_requested(entry_id.into());
    app.invoke_tab_context_requested(1);
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);

    let tabs_before = app.get_tabs().row_count();
    app.invoke_tab_context_requested(0);
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);
}

#[test]
fn 标签右键菜单的新建分页在普通与系统工具标签上都生效() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let layout = layout_with(2);
    let entry_id = layout.tabs[0].entries[0].clone();
    let (app, windows, _) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    let tabs_before = app.get_tabs().row_count();
    app.invoke_entry_menu_requested(entry_id.into());
    app.invoke_tab_context_requested(1);
    app.invoke_menu_action(action::NEW_TAB);
    assert_created_and_selected(&app, tabs_before);

    // 系统工具标签（index 0）没有 tab_id，也不该影响新建
    let tabs_before = app.get_tabs().row_count();
    app.invoke_tab_context_requested(0);
    app.invoke_menu_action(action::NEW_TAB);
    assert_created_and_selected(&app, tabs_before);
}

#[test]
fn 空白右键菜单的新建分页不受上次菜单上下文影响() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let layout = layout_with(2);
    let entry_id = layout.tabs[0].entries[0].clone();
    let (app, windows, _) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    let tabs_before = app.get_tabs().row_count();
    app.invoke_entry_menu_requested(entry_id.into());
    app.invoke_menu_action(action::BLANK_NEW_TAB);
    assert_created_and_selected(&app, tabs_before);

    let tabs_before = app.get_tabs().row_count();
    app.invoke_tab_context_requested(1);
    app.invoke_menu_action(action::BLANK_NEW_TAB);
    assert_created_and_selected(&app, tabs_before);
}
