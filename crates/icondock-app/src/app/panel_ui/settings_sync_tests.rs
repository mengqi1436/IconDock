//! 切主题、切配色后选中态回写的测试。
//!
//! 缺陷：`set_theme_setting` 与 `set_color_family_setting` 改了设置、应用了外观、
//! 写了盘，唯独没有把选中态写回界面属性 `settings-theme` 与
//! `settings-color-family`（全仓只有 attach 写过），芯片的选中态是只读比较，
//! 于是切完之后芯片还停在旧的选择上。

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

/// 切主题后选中态跟随实际生效的主题：写回的是按设置算出的规范索引，
/// 不是界面传来的原始 index
#[test]
fn 切主题后选中态跟随实际生效的主题() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    // 默认主题是跟随系统，attach 写入的选中态是 0
    assert_eq!(app.get_settings_theme(), 0, "初始选中态应当是跟随系统（0）");

    // 点"深色"：外观实际生效为深色，选中态属性也应当跟到 2
    app.invoke_settings_theme_changed(2);
    assert_eq!(app.get_settings_theme(), 2, "点深色后选中态应当是 2");

    // 点回"跟随系统"
    app.invoke_settings_theme_changed(0);
    assert_eq!(
        app.get_settings_theme(),
        0,
        "点回跟随系统后选中态应当回到 0"
    );
}

/// 切配色后选中态跟随实际生效的家族：属性写的是家族在 ALL 里的规范位置，
/// 越界的 index 落到 clamp 后的实际家族上，而不是原样写回
#[test]
fn 切配色后选中态跟随实际生效的家族() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    // 点第 4 张色卡（琥珀橙）：选中态应当跟到 3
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

    // 负数 -5 被 clamp 到首位（苹果蓝），选中态回到规范位置 0
    app.invoke_settings_family_changed(-5);
    assert_eq!(
        app.get_settings_color_family(),
        0,
        "负数 -5 落到首位家族，选中态应当是规范位置 0"
    );
}

/// 勾选系统工具按界面传来的 key 解析到对应工具并落库，未知键原样忽略。
/// 这条查找与条目 ID 的解析（actions::system_tool_of）共用同一条路径，
/// 这里锁住两边不分叉
#[test]
fn 勾选系统工具按界面键解析并回写勾选态() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);

    // 勾上"运行"：设置生效，气泡模型里那一项的勾选态跟着翻
    app.invoke_settings_tool_toggled("run".into(), true);
    let state = super::dispatch(|st| {
        let mut run_enabled = None;
        for i in 0..st.settings_tools_model.row_count() {
            if let Some(row) = st.settings_tools_model.row_data(i) {
                if row.key == "run" {
                    run_enabled = Some(row.enabled);
                }
            }
        }
        (st.settings.is_tool_enabled(SystemTool::Run), run_enabled)
    })
    .expect("面板应当已初始化");
    assert!(state.0, "勾选应当写进设置");
    assert_eq!(state.1, Some(true), "气泡模型的勾选态应当跟着翻");

    // 取消勾选同样生效
    app.invoke_settings_tool_toggled("run".into(), false);
    assert!(
        !super::dispatch(|st| st.settings.is_tool_enabled(SystemTool::Run))
            .expect("面板应当已初始化")
    );

    // key 没有对应工具时原样忽略，不改任何设置
    app.invoke_settings_tool_toggled("不存在".into(), true);
    assert!(
        !super::dispatch(|st| st.settings.is_tool_enabled(SystemTool::Run))
            .expect("面板应当已初始化"),
        "未知键不应当改动设置"
    );
}

/// 分区导航第 `index` 段的中心（面板坐标）。气泡挂在面板右上：x = 720-336-8 = 376、
/// y = 标签栏高 52 + 8 = 60（见 app.slint 里 settings-pop 的定位）；导航在气泡内
/// (16, 52)、304 宽四段等分（槽两侧内边距 2、段间 2、段宽 73.5，见 SegmentedControl）
fn nav_segment_center(index: usize) -> slint::LogicalPosition {
    slint::LogicalPosition::new(376.0 + 18.0 + index as f32 * 75.5 + 36.75, 60.0 + 68.0)
}

/// 录制中切页要先发取消回调（settings_pop.slint 分区导航 picked 的分支）。
/// 真实的录制态在测试里造不出来（热键句柄只能由真实注册构造），所以这里只测
/// 界面分支的接线：录制标志为真时切页要发出 hotkey-cancel，为假时不发。
/// 挂计数回调会替换掉接线时挂的那个，没关系——这条测试要验证的就是界面分支会发出它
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

    // 录制标志置真（界面属性可写）：点"通用"段，先发取消再切页
    app.set_settings_hotkey_recording(true);
    click(nav_segment_center(2));
    assert_eq!(cancels.get(), 1, "录制中切页应当发出一次热键取消");
    assert_eq!(app.get_settings_page(), 2, "点击分区导航应当切到通用页");

    // 录制标志为假时切页不再发取消
    app.set_settings_hotkey_recording(false);
    click(nav_segment_center(3));
    assert_eq!(cancels.get(), 1, "非录制态切页不该再发取消");
    assert_eq!(app.get_settings_page(), 3, "第二次点击应当切到工具页");
}

/// 启动时以真实 Run 值为准：安装器没勾开机自启（Run 值不存在）而配置里还是默认的
/// true 时，界面与设置都要显示关，并把同步结果持久化，配置不再残留错误的值。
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

/// 反向：配置里是关、但 Run 值确实存在（例如安装器勾了开机自启）时，启动后显示开。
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
