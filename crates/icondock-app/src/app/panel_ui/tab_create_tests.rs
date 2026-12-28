//! 新建分页入口（标签栏加号、标签右键菜单、分页空白处右键菜单）的行为回归。
//!
//! 加号不依赖「上次右键的是谁」，因此右键过条目或任意标签之后点加号、
//! 以及在系统工具标签右键菜单里点「新建分页」，都必须新建分页并切到新页。

use icondock_core::model::Settings;
use slint::Model;

use super::menus::action;
use super::snapshots::{build_panel, install_platform, show_window, PANEL_HEIGHT, PANEL_WIDTH};
use super::test_support::layout_with;
use super::App;

/// 断言刚新建了一个空白用户分页并切了过去：标签行数 +1（第 0 项固定系统工具）、
/// 选中下标指向末尾的新分页，行模型随之清空。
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

/// 加号回调：先右键过普通条目、再右键标签（普通标签或系统工具标签），点加号照样新建并切过去。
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

    // 1. 只右键过普通条目后点加号
    app.invoke_entry_menu_requested(entry_id.clone().into());
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);

    // 2. 右键普通条目后再右键普通标签（index=1）点加号
    let tabs_before = app.get_tabs().row_count();
    app.invoke_entry_menu_requested(entry_id.into());
    app.invoke_tab_context_requested(1);
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);

    // 3. 再右键系统工具标签（index=0）点加号
    let tabs_before = app.get_tabs().row_count();
    app.invoke_tab_context_requested(0);
    app.invoke_tab_create_requested();
    assert_created_and_selected(&app, tabs_before);
}

/// 标签右键菜单的「新建分页」（action 12）：在普通标签和系统工具标签（index 0）右键菜单里都要生效。
#[test]
fn 标签右键菜单的新建分页在普通与系统工具标签上都生效() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let layout = layout_with(2);
    let entry_id = layout.tabs[0].entries[0].clone();
    let (app, windows, _) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    // 普通标签右键菜单
    let tabs_before = app.get_tabs().row_count();
    app.invoke_entry_menu_requested(entry_id.into());
    app.invoke_tab_context_requested(1);
    app.invoke_menu_action(action::NEW_TAB);
    assert_created_and_selected(&app, tabs_before);

    // 系统工具标签右键菜单（index=0 没有 tab_id，也不该影响新建）
    let tabs_before = app.get_tabs().row_count();
    app.invoke_tab_context_requested(0);
    app.invoke_menu_action(action::NEW_TAB);
    assert_created_and_selected(&app, tabs_before);
}

/// 分页空白处右键菜单的「新建分页」（action 23）：menu_ctx 停在条目或标签上时也不受影响。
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
