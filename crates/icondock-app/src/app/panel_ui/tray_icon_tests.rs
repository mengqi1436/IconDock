//! 托盘图标开关的测试：拨开关后设置落库、选中态回写；空白菜单的退出动作不误触别的动作。
//! 图标本身的显隐要真实的托盘窗口，测试平台造不出来，只能真机验证
use icondock_core::model::Settings;
use icondock_core::storage;

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

/// 拨动托盘图标开关：设置落库，选中态跟着拨到实际生效的值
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

/// 面板还没装好时按显示处理：这个开关默认是开，读不到设置时不能把图标藏掉
#[test]
fn 没装面板时托盘图标按显示处理() {
    assert!(super::tray_icon_setting());
}

/// 上次关掉的，这次打开界面时开关就是关；app::run 也是靠同一个设置决定建不建图标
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

/// 空白菜单的退出动作只负责退出：不会被当成同一段编号里的新建分页等别的动作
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
