//! 系统工具标签右键菜单（连续勾选系统工具）与设置三页精简的行为回归。

use icondock_core::model::{Settings, SystemTool, Theme};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{Model, Rgb8Pixel, SharedPixelBuffer};

use super::snapshots::{
    build_panel, install_platform, is_accent, pixel_at, show_window, PANEL_HEIGHT, PANEL_WIDTH,
};
use super::test_support::layout_with;

const MENU_BG: [u8; 3] = [0x3a, 0x3a, 0x3c];

fn click(window: &super::snapshots::PanelWindows, pos: (f32, f32), button: PointerEventButton) {
    let position = slint::LogicalPosition::new(pos.0, pos.1);
    window
        .main
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    window
        .main
        .dispatch_event(WindowEvent::PointerReleased { position, button });
}

fn is_menu_bg(p: Rgb8Pixel) -> bool {
    p.r.abs_diff(MENU_BG[0]) <= 3 && p.g.abs_diff(MENU_BG[1]) <= 3 && p.b.abs_diff(MENU_BG[2]) <= 3
}

fn snapshot_rgb(
    window: &super::snapshots::PanelWindows,
    name: &str,
) -> SharedPixelBuffer<Rgb8Pixel> {
    super::snapshots::panel_shot(&window.main, name, false)
}

/// 系统标签右键菜单外框左上角在窗口坐标里的位置：右键按在系统芯片 (50, 25) 时左缘为 38；
/// 菜单高 493 超出内容区高度，弹出层被贴到窗口下缘内（520 - 493 = 27），由快照实测核对。
const SYS_MENU: (u32, u32) = (38, 27);
/// 工具项 i 的中心 y（窗口坐标）：前两项「添加」「新建分页」+ 一条分隔线之后是 15 个工具。
fn tool_row_center_y(i: u32) -> u32 {
    SYS_MENU.1 + 4 + 2 * 28 + 9 + 28 * i + 14
}
fn tool_check_pixels(shot: &SharedPixelBuffer<Rgb8Pixel>, i: u32) -> usize {
    let (x0, x1) = (SYS_MENU.0 + 10, SYS_MENU.0 + 22);
    let cy = tool_row_center_y(i);
    super::snapshots::count_pixels(shot, x0, cy - 8, x1, cy + 8, is_accent)
}

fn menu_is_open(shot: &SharedPixelBuffer<Rgb8Pixel>) -> bool {
    is_menu_bg(pixel_at(shot, SYS_MENU.0 + 180, tool_row_center_y(1)))
}

#[test]
fn 系统标签菜单连续点两个工具项两次都真实切换且菜单仍开着() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Dark,
        ..Settings::default()
    };
    let (_app, windows, _) = build_panel(dir.path(), &layout_with(2), &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    click(&windows, (50.0, 25.0), PointerEventButton::Right);
    let shot = snapshot_rgb(&windows, "19-system-tab-tools-menu-initial");
    assert!(menu_is_open(&shot), "右键系统工具标签后菜单应当弹出");
    assert!(super::dispatch(|st| st.tab_menu_model.row_count() == 18).expect("面板已初始化"));

    // 默认：此电脑(0) 开、运行(11) 关
    assert!(
        tool_check_pixels(&shot, 0) >= 8,
        "此电脑初始勾选勾号应当可见"
    );
    assert_eq!(tool_check_pixels(&shot, 11), 0, "运行初始未勾选不该有蓝勾");

    // 第一次连续点：此电脑勾掉、运行勾上
    click(
        &windows,
        (SYS_MENU.0 as f32 + 100.0, tool_row_center_y(0) as f32),
        PointerEventButton::Left,
    );
    click(
        &windows,
        (SYS_MENU.0 as f32 + 100.0, tool_row_center_y(11) as f32),
        PointerEventButton::Left,
    );
    let shot1 = snapshot_rgb(&windows, "19-system-tab-tools-menu-toggled");
    assert!(menu_is_open(&shot1), "连点两个工具项后菜单仍应当开着");
    assert_eq!(
        tool_check_pixels(&shot1, 0),
        0,
        "此电脑第一次点击后勾号应消失"
    );
    assert!(
        tool_check_pixels(&shot1, 11) >= 8,
        "运行第一次点击后勾号应出现"
    );
    assert!(
        super::dispatch(|st| !st.settings.is_tool_enabled(SystemTool::ThisPc)
            && st.settings.is_tool_enabled(SystemTool::Run))
        .expect("面板已初始化")
    );

    // 第二次再点这两个：此电脑勾回、运行勾回（关），菜单依旧不关
    click(
        &windows,
        (SYS_MENU.0 as f32 + 100.0, tool_row_center_y(0) as f32),
        PointerEventButton::Left,
    );
    click(
        &windows,
        (SYS_MENU.0 as f32 + 100.0, tool_row_center_y(11) as f32),
        PointerEventButton::Left,
    );
    let shot2 = snapshot_rgb(&windows, "19-system-tab-tools-menu-restored");
    assert!(menu_is_open(&shot2), "再连点两次后菜单仍应当开着");
    assert!(
        tool_check_pixels(&shot2, 0) >= 8,
        "此电脑第二次点击后勾号应恢复"
    );
    assert_eq!(
        tool_check_pixels(&shot2, 11),
        0,
        "运行第二次点击后勾号应消失"
    );
    assert!(
        super::dispatch(|st| st.settings.is_tool_enabled(SystemTool::ThisPc)
            && !st.settings.is_tool_enabled(SystemTool::Run))
        .expect("面板已初始化")
    );
}

#[test]
fn 系统标签工具动作不看菜单上下文直接分派且边界外不动() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _) = build_panel(dir.path(), &layout_with(2), &Settings::default(), &[]);

    // 故意把 menu_ctx 停在一个普通条目上，再发工具菜单动作：必须直接分派给工具，不看 menu_ctx
    let entry_id = {
        let layout = layout_with(2);
        layout.tabs[0].entries[0].clone()
    };
    app.invoke_entry_menu_requested(entry_id.into());

    // 31 对应第一个工具 ThisPc（默认开 -> 关），45 对应最后一个 EmptyRecycleBin（默认关 -> 开）
    app.invoke_menu_action(31);
    app.invoke_menu_action(45);
    assert!(super::dispatch(|st| {
        !st.settings.is_tool_enabled(SystemTool::ThisPc)
            && st.settings.is_tool_enabled(SystemTool::EmptyRecycleBin)
    })
    .expect("面板已初始化"));

    // 30 与 46 不在工具段内，不能误触发
    app.invoke_menu_action(30);
    app.invoke_menu_action(46);
    assert!(super::dispatch(|st| {
        !st.settings.is_tool_enabled(SystemTool::ThisPc)
            && st.settings.is_tool_enabled(SystemTool::EmptyRecycleBin)
    })
    .expect("面板已初始化"));
}

#[test]
fn 系统标签菜单含分隔线与全部工具且无重命名删除普通标签菜单照旧即点即关() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Dark,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(dir.path(), &layout_with(2), &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);

    click(&windows, (50.0, 25.0), PointerEventButton::Right);
    let shot = snapshot_rgb(&windows, "19-system-tab-tools-menu-layout");
    assert!(menu_is_open(&shot));
    // 结构断言：前三项是添加、新建分页、分隔线（没有重命名/删除），随后是 15 个工具标题
    super::dispatch(|st| {
        let m = &st.tab_menu_model;
        assert_eq!(m.row_count(), 18);
        assert_eq!(m.row_data(0).unwrap().title.as_str(), "添加");
        assert_eq!(m.row_data(1).unwrap().title.as_str(), "新建分页");
        assert!(m.row_data(2).unwrap().line);
        for (i, tool) in SystemTool::ALL.iter().enumerate() {
            let row = m.row_data(3 + i).unwrap();
            assert_eq!(row.title.as_str(), tool.display_name());
            assert_eq!(
                row.action,
                super::menus::action::TOOL_TOGGLE_FIRST + i as i32
            );
        }
    })
    .expect("面板已初始化");
    // 菜单装下 15 个工具后远高于旧的 129px 五项菜单：y=450 处仍应是菜单底
    assert!(
        is_menu_bg(pixel_at(&shot, SYS_MENU.0 + 180, 450)),
        "系统标签菜单应当一直延伸到下方列出 15 个工具"
    );
    // 添加与新建分页之间没有分隔线，新建分页与工具列表之间有一条分隔线（y = 27 + 64 = 91）
    assert!(is_menu_bg(pixel_at(&shot, SYS_MENU.0 + 180, 60)));
    let sep = pixel_at(&shot, SYS_MENU.0 + 180, SYS_MENU.1 + 64);
    assert!(
        (sep.r as i32 - 81).abs() <= 3 && (sep.g as i32 - 81).abs() <= 3,
        "工具列表上方应当是分隔线，实际 ({},{},{})",
        sep.r,
        sep.g,
        sep.b
    );

    // 系统标签菜单里的「添加」（第一项）点击后打开添加窗口并关掉菜单
    click(
        &windows,
        (SYS_MENU.0 as f32 + 100.0, (SYS_MENU.1 + 18) as f32),
        PointerEventButton::Left,
    );
    let after_add = snapshot_rgb(&windows, "19-system-tab-tools-menu-add-closed");
    assert!(
        !menu_is_open(&after_add),
        "点普通动作「添加」后菜单应当关闭"
    );
    assert!(
        super::dispatch(|st| st.add_open()).expect("面板已初始化"),
        "系统标签菜单的「添加」应当打开添加窗口"
    );
    super::dispatch(|st| st.close_add_window()).expect("面板已初始化");

    // 普通标签（index 1）右键：保持原有菜单（含分隔线共 5 行），「新建分页」点一项立即关菜单并新建分页
    click(&windows, (160.0, 25.0), PointerEventButton::Right);
    let normal = snapshot_rgb(&windows, "normal-tab-menu-unchanged");
    let left = 148; // tab1 x = 116，点在窗口 x=160 -> menu-x = 116 + (160-128) = 148；菜单顶 y = 52
    super::dispatch(|st| {
        let m = &st.tab_menu_model;
        assert_eq!(m.row_count(), 5, "普通标签菜单含分隔线共 5 行");
        assert_eq!(m.row_data(0).unwrap().title.as_str(), "重命名");
        assert_eq!(m.row_data(1).unwrap().title.as_str(), "删除");
        assert!(m.row_data(1).unwrap().enabled);
        assert_eq!(m.row_data(3).unwrap().title.as_str(), "添加");
        assert_eq!(m.row_data(4).unwrap().title.as_str(), "新建分页");
    })
    .expect("面板已初始化");
    assert!(is_menu_bg(pixel_at(&normal, left + 180, 53 + 17)));
    assert!(is_menu_bg(pixel_at(&normal, left + 180, 177)));
    assert!(
        !is_menu_bg(pixel_at(&normal, left + 180, 183)),
        "普通标签菜单高度仍是 129，不应拉长到列出 15 个工具"
    );
    let tabs_before = app.get_tabs().row_count();
    // 普通标签菜单「新建分页」是最后一行，中心 y = 52 + 4 + 28 + 28 + 9 + 28 + 14 = 163
    click(
        &windows,
        (left as f32 + 100.0, 163.0),
        PointerEventButton::Left,
    );
    assert_eq!(
        app.get_tabs().row_count(),
        tabs_before + 1,
        "普通标签菜单新建分页仍生效"
    );
    let closed = snapshot_rgb(&windows, "normal-tab-menu-closed-after-pick");
    assert!(
        !is_menu_bg(pixel_at(&closed, left + 180, 163)),
        "普通标签菜单点「新建分页」后应立即关闭"
    );
}

#[test]
fn 条目与空白菜单默认点一项立即关菜单() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Dark,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(dir.path(), &layout_with(2), &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    super::snapshots::fill_icons(&[]);

    // 条目菜单：右键第一格 (40, 92)，菜单外框 (52, 104) 起，点恒可用的「打开」（中心 y = 122）
    click(&windows, (40.0, 92.0), PointerEventButton::Right);
    let entry_shot = snapshot_rgb(&windows, "entry-menu-default-open");
    assert!(
        is_menu_bg(pixel_at(&entry_shot, 230, 122)),
        "条目菜单应当弹出"
    );
    click(&windows, (202.0, 122.0), PointerEventButton::Left);
    let entry_closed = snapshot_rgb(&windows, "entry-menu-default-closed");
    assert!(
        !is_menu_bg(pixel_at(&entry_closed, 230, 122)),
        "条目菜单点一项后应立即关闭"
    );

    // 空白菜单：右键 (100, 400)，菜单外框 (100, 391) 起，点「新建分页」（中心 y = 465）
    click(&windows, (100.0, 400.0), PointerEventButton::Right);
    let blank_shot = snapshot_rgb(&windows, "blank-menu-default-open");
    assert!(
        is_menu_bg(pixel_at(&blank_shot, 270, 465)),
        "空白菜单应当弹出"
    );
    let tabs_before = app.get_tabs().row_count();
    click(&windows, (180.0, 465.0), PointerEventButton::Left);
    let blank_closed = snapshot_rgb(&windows, "blank-menu-default-closed");
    assert!(
        !is_menu_bg(pixel_at(&blank_closed, 270, 465)),
        "空白菜单点一项后应立即关闭"
    );
    assert_eq!(
        app.get_tabs().row_count(),
        tabs_before + 1,
        "空白菜单新建分页仍生效"
    );
}
