//! 托盘图标开关与退出菜单测试。图标真实显隐要系统托盘窗口，测试平台造不出来，只能真机验证。
use icondock_core::model::Settings;
use icondock_core::storage;

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

#[test]
fn 拨动托盘图标开关会落库并回写选中态() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    assert!(
        app.get_settings_tray_icon(),
        "默认显示托盘图标，attach 应当把开关写成开"
    );

    app.invoke_settings_tray_icon_changed(false);
    assert!(!app.get_settings_tray_icon(), "关掉后选中态应当是关");
    assert_eq!(super::dispatch(|st| st.settings.tray_icon), Some(false));
    let saved = storage::load_settings(dir.path())
        .expect("读回设置不应失败")
        .into_value();
    assert!(!saved.tray_icon, "关掉应当写进 settings.json");

    app.invoke_settings_tray_icon_changed(true);
    assert!(app.get_settings_tray_icon());
    let saved = storage::load_settings(dir.path())
        .expect("读回设置不应失败")
        .into_value();
    assert!(saved.tray_icon);
}

/// 读不到设置时按显示处理（默认开），不能因为面板没装好就把图标藏掉
#[test]
fn 没装面板时托盘图标按显示处理() {
    assert!(super::tray_icon_setting());
}

#[test]
fn 启动时托盘图标开关跟着设置走() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        tray_icon: false,
        ..Settings::default()
    };
    let (app, _windows, _platform) = build_panel(dir.path(), &layout_with(3), &settings, &[]);

    assert!(!app.get_settings_tray_icon());
    assert!(!super::tray_icon_setting());
}

#[test]
fn 空白菜单的退出动作不改动布局() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    let before = super::dispatch(|st| st.layout.tabs.len());
    super::dispatch(|st| st.menu_action(super::action::BLANK_QUIT));
    let after = super::dispatch(|st| st.layout.tabs.len());

    assert_eq!(before, after, "退出动作不该新建或删除分页");
    assert_eq!(super::dispatch(|st| st.settings.tray_icon), Some(true));
}
