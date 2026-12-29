//! 设置项修改后回写界面选中态的测试。芯片选中态是只读比较界面属性的，
//! 光改设置不写回 `settings-theme` / `settings-color-family`，芯片会停在旧选择。

use std::cell::Cell;
use std::rc::Rc;

use icondock_core::model::{ColorFamily, Settings, SystemTool};
use slint::platform::{PointerEventButton, WindowEvent};

use slint::Model;

use super::snapshots::{
    build_panel, build_panel_with_autostart, install_platform, show_window, PANEL_HEIGHT,
    PANEL_WIDTH,
};
use super::test_support::layout_with;

#[test]
fn 切主题后选中态跟随实际生效的主题() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    assert_eq!(app.get_settings_theme(), 0, "初始选中态应当是跟随系统（0）");

    app.invoke_settings_theme_changed(2);
    assert_eq!(app.get_settings_theme(), 2, "点深色后选中态应当是 2");

    app.invoke_settings_theme_changed(0);
    assert_eq!(
        app.get_settings_theme(),
        0,
        "点回跟随系统后选中态应当回到 0"
    );
}

/// 属性要写家族在 `ColorFamily::ALL` 里的规范位置，越界 index 必须写回 clamp 后的位置
#[test]
fn 切配色后选中态跟随实际生效的家族() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    app.invoke_settings_family_changed(3);
    assert_eq!(
        app.get_settings_color_family(),
        3,
        "点第 4 张色卡后选中态应当是 3"
    );

    // 越界 99 被 clamp 到末位（暗紫），选中态是末位的规范位置，不是原始的 99
    let last = (ColorFamily::ALL.len() - 1) as i32;
    app.invoke_settings_family_changed(99);
    assert_eq!(
        app.get_settings_color_family(),
        last,
        "越界 99 落到末位家族，选中态应当是规范位置 {last}"
    );

    app.invoke_settings_family_changed(-5);
    assert_eq!(
        app.get_settings_color_family(),
        0,
        "负数 -5 落到首位家族，选中态应当是规范位置 0"
    );
}

#[test]
fn 系统工具菜单模型标题勾选态实时刷新并落库() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    let run_idx = SystemTool::ALL
        .iter()
        .position(|t| *t == SystemTool::Run)
        .expect("运行工具在 ALL 里") as i32;
    let run_act = super::menus::action::TOOL_TOGGLE_FIRST + run_idx;
    app.invoke_menu_action(run_act);
    super::dispatch(|st| st.prepare_tab_menu(0)).expect("面板应当已初始化");
    let row_at = run_idx as usize + 3; // 前三行是添加、新建分页、分隔线
    let state = super::dispatch(|st| {
        let row = st
            .tab_menu_model
            .row_data(row_at)
            .expect("运行工具在菜单模型里");
        (st.settings.is_tool_enabled(SystemTool::Run), row)
    })
    .expect("面板应当已初始化");
    assert!(state.0, "勾选应当写进设置");
    assert!(state.1.checked, "菜单模型的勾选态应当跟着翻成开");
    assert_eq!(state.1.title.as_str(), SystemTool::Run.display_name());
    assert_eq!(state.1.action, run_act);
    assert!(state.1.enabled && !state.1.line);
    let saved = icondock_core::storage::load_settings(dir.path())
        .expect("读设置不应失败")
        .into_value();
    assert!(
        saved.is_tool_enabled(SystemTool::Run),
        "勾选应当持久化到 settings.json"
    );

    app.invoke_menu_action(run_act);
    let state = super::dispatch(|st| {
        let row = st
            .tab_menu_model
            .row_data(row_at)
            .expect("运行工具在菜单模型里");
        (st.settings.is_tool_enabled(SystemTool::Run), row.checked)
    })
    .expect("面板应当已初始化");
    assert_eq!(state, (false, false));

    super::dispatch(|st| {
        assert_eq!(st.tab_menu_model.row_count(), SystemTool::ALL.len() + 3);
        for (i, tool) in SystemTool::ALL.iter().enumerate() {
            let row = st.tab_menu_model.row_data(3 + i).expect("15 行齐全");
            assert_eq!(row.title.as_str(), tool.display_name());
            assert_eq!(
                row.action,
                super::menus::action::TOOL_TOGGLE_FIRST + i as i32
            );
            assert_eq!(row.checked, st.settings.is_tool_enabled(*tool));
        }
    })
    .expect("面板应当已初始化");
}

/// 分区导航第 `index` 段的中心（面板坐标）：按 app.slint 里气泡位置与气泡内导航内边距手算
fn nav_segment_center(index: usize) -> slint::LogicalPosition {
    let option_w = (304.0 - 4.0 - 2.0 * 2.0) / 3.0;
    slint::LogicalPosition::new(
        376.0 + 16.0 + 2.0 + index as f32 * (option_w + 2.0) + option_w / 2.0,
        60.0 + 68.0,
    )
}

#[test]
fn 设置只有三页且没有工具页() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: icondock_core::model::Theme::Light,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(dir.path(), &layout_with(3), &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    app.invoke_open_settings();

    let click = |pos: slint::LogicalPosition| {
        windows.main.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        windows.main.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
    };
    for page in 0..3 {
        click(nav_segment_center(page));
        assert_eq!(
            app.get_settings_page(),
            page as i32,
            "点击第 {page} 段应当切到该页"
        );
    }

    // 浅色下选中分段的底是纯白 #ffffff（未选中段是半透明 Theme.tile），数导航带里的纯白像素：
    // 有效页码 0..2 各有一块选中底；页码 3 不属于任何分段时一块都不该有
    let white_in_nav = |page: i32| {
        app.set_settings_page(page);
        let shot = super::snapshots::panel_shot(
            &windows.main,
            &format!("settings-three-pages-{page}"),
            true,
        );
        super::snapshots::count_pixels(&shot, 392, 114, 695, 142, |p| {
            p.r >= 250 && p.g >= 250 && p.b >= 250
        })
    };
    for page in 0..3 {
        assert!(
            white_in_nav(page) > 500,
            "第 {page} 页应当有选中的导航分段块"
        );
    }
    assert!(
        white_in_nav(3) < 50,
        "页码 3 不应再对应任何设置分段（工具页已移除）"
    );
}

/// 真实热键录制态在测试里造不出来（热键句柄只能真实注册得到），这里直接写录制标志测界面分支：
/// 录制中切页要发出 hotkey-cancel，非录制不发。测试用自己的计数回调替换原回调。
#[test]
fn 录制中切页先发出热键取消() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    app.invoke_open_settings();

    let cancels = Rc::new(Cell::new(0u32));
    let hits = cancels.clone();
    app.on_settings_hotkey_cancel(move || hits.set(hits.get() + 1));

    let click = |pos: slint::LogicalPosition| {
        windows.main.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        windows.main.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
    };

    app.set_settings_hotkey_recording(true);
    click(nav_segment_center(2));
    assert_eq!(cancels.get(), 1, "录制中切页应当发出一次热键取消");
    assert_eq!(app.get_settings_page(), 2, "点击分区导航应当切到通用页");

    app.set_settings_hotkey_recording(false);
    click(nav_segment_center(1));
    assert_eq!(cancels.get(), 1, "非录制态切页不该再发取消");
    assert_eq!(app.get_settings_page(), 1, "第二次点击应当切到配色页");
}

/// 自启以系统真实 Run 值为准：Run 值不存在时覆盖配置里的默认开并落盘
#[test]
fn 启动时未自启的真实状态覆盖配置默认开() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    assert!(
        !app.get_settings_autostart(),
        "Run 值不存在时界面开关应当显示关"
    );
    let synced = super::dispatch(|st| st.settings.autostart).expect("面板应当已初始化");
    assert!(!synced, "Run 值不存在时设置应当同步为关");
    let saved = icondock_core::storage::load_settings(dir.path())
        .expect("读设置不应失败")
        .into_value()
        .autostart;
    assert!(!saved, "同步后的值应当持久化到 settings.json");
}

#[test]
fn 启动时真实自启状态覆盖配置里的关() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        autostart: false,
        ..Settings::default()
    };
    let (app, _windows, _platform) =
        build_panel_with_autostart(dir.path(), &layout_with(3), &settings, &[], true);

    assert!(
        app.get_settings_autostart(),
        "Run 值存在时界面开关应当显示开"
    );
    let synced = super::dispatch(|st| st.settings.autostart).expect("面板应当已初始化");
    assert!(synced, "Run 值存在时设置应当同步为开");
    let saved = icondock_core::storage::load_settings(dir.path())
        .expect("读设置不应失败")
        .into_value()
        .autostart;
    assert!(saved, "同步后的值应当持久化到 settings.json");
}
