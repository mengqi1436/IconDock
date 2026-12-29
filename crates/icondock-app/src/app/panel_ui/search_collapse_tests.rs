//! 顶部搜索入口收起/展开行为测试。几何按面板宽 720、标签栏高 52 推：
//! 搜索槽右缘 x = 720 - 12 - 36 - 8 = 664；收起时放大镜按钮 36x36 占 x 628..664，
//! 展开后输入框 240x40 占 x 424..664。断言只看像素与 `search-query`。

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{LogicalPosition, Rgb8Pixel, SharedPixelBuffer};

use super::snapshots::{
    build_panel, count_pixels, install_platform, panel_shot, sample_layout_many, show_window,
    PANEL_HEIGHT, PANEL_WIDTH,
};
use icondock_core::model::{Settings, TabBarPos, Theme};

/// 输入框底是白色，面板底 #f5f5f7，靠 >=250 区分
fn is_field_white(p: Rgb8Pixel) -> bool {
    p.r >= 250 && p.g >= 250 && p.b >= 250
}

/// 浅色主题的 `text-dim`（#6e6e73），放大镜与占位文字用它画
fn is_text_dim(p: Rgb8Pixel) -> bool {
    (p.r as i32 - 110).abs() <= 24
        && (p.g as i32 - 110).abs() <= 24
        && (p.b as i32 - 115).abs() <= 24
}

fn field_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 430, 12, 660, 44, is_field_white)
}

fn icon_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 630, 10, 662, 42, is_text_dim)
}

fn placeholder_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 430, 12, 660, 44, is_text_dim)
}

fn move_pointer(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
}

fn press_at(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(x, y),
        button: PointerEventButton::Left,
    });
}

fn release_at(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(x, y),
        button: PointerEventButton::Left,
    });
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    move_pointer(window, x, y);
    press_at(window, x, y);
    release_at(window, x, y);
}

/// 除了画面收回成图标，还要确认焦点回到面板（还能打字触发搜索）
fn assert_collapsed_with_focus(app: &crate::App, window: &MinimalSoftwareWindow, name: &str) {
    let shot = panel_shot(window, name, true);
    assert_eq!(
        field_pixels(&shot),
        0,
        "{name}: 单击空白后搜索栏应当收回，实际仍有 {} 个输入框底色像素",
        field_pixels(&shot)
    );
    assert!(
        icon_pixels(&shot) > 8,
        "{name}: 收回后放大镜图标应当回到原位，实际 {} 个描边像素",
        icon_pixels(&shot)
    );
    assert!(!app.get_search_open(), "{name}: 收回后展开状态应为假");
    type_key(window, "a");
    assert_eq!(
        app.get_search_query(),
        "a",
        "{name}: 收回后焦点应回到面板，打字应进查询词"
    );
}

fn assert_open_shot(
    window: &MinimalSoftwareWindow,
    name: &str,
) -> slint::SharedPixelBuffer<Rgb8Pixel> {
    let shot = panel_shot(window, name, true);
    let field = field_pixels(&shot);
    assert!(
        field > 2000,
        "{name}: 搜索栏应当展开，实际 {field} 个输入框底色像素"
    );
    shot
}

fn open_by_icon(window: &MinimalSoftwareWindow, name: &str) {
    click(window, ICON_CENTER.0, ICON_CENTER.1);
    assert_open_shot(window, name);
}

/// 敲一个字符（不带修饰键）：焦点在输入框时进输入框，否则走面板的"打字即搜索"
fn type_key(window: &MinimalSoftwareWindow, text: &str) {
    window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
}

const ICON_CENTER: (f32, f32) = (646.0, 26.0);

fn panel_of(
    dir: &std::path::Path,
    layout: &icondock_core::model::Layout,
) -> (crate::App, super::snapshots::PanelWindows) {
    let settings = Settings {
        theme: Theme::Light,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(dir, layout, &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    (app, windows)
}

fn panel(dir: &std::path::Path) -> (crate::App, super::snapshots::PanelWindows) {
    let settings = Settings {
        theme: Theme::Light,
        ..Settings::default()
    };
    let (app, windows, _) =
        build_panel(dir, &sample_layout_many(TabBarPos::Top, 64), &settings, &[]);
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    (app, windows)
}

#[test]
fn 默认收起只留放大镜图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, windows) = panel(dir.path());

    let shot = panel_shot(&windows.main, "search-collapsed", true);
    let field = field_pixels(&shot);
    let icon = icon_pixels(&shot);
    assert_eq!(
        field, 0,
        "默认状态搜索输入框不该出现，实际 {field} 个输入框底色像素"
    );
    assert!(
        icon > 8,
        "收起时槽位上应当有放大镜图标，实际只有 {icon} 个描边像素"
    );
}

#[test]
fn 单击图标展开搜索栏且查询词仍可双向赋值() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let shot = panel_shot(&windows.main, "search-opened", true);
    let field = field_pixels(&shot);
    assert!(
        field > 2000,
        "单击图标后输入框应当展开，实际 {field} 个输入框底色像素"
    );
    let placeholder_before = placeholder_pixels(&shot);

    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "展开后打字应当进到查询词里");
    let typed = panel_shot(&windows.main, "search-typed-in-field", true);
    let placeholder_after = placeholder_pixels(&typed);
    assert!(
        placeholder_after < placeholder_before,
        "打字进输入框后占位文字应当消失，实际 {placeholder_before} → {placeholder_after}"
    );
    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());
    assert_eq!(app.get_search_query(), "wx", "查询词应当可以双向赋值");
}

#[test]
fn 直接打字展开搜索栏() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    windows
        .main
        .dispatch_event(WindowEvent::KeyPressed { text: "a".into() });
    assert_eq!(app.get_search_query(), "a", "打字应当进到查询词里");
    assert_open_shot(&windows.main, "search-typed");
}

/// 若搜索栏在「失去焦点且查询为空」时自动收起，输入框被销毁后弹出物关闭把焦点还给它，
/// 焦点就会落空、打字失效。所以搜索栏不能靠失焦自动收起。
#[test]
fn 设置气泡开关后打字仍可用() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    app.set_search_query("".into());
    app.invoke_search_query_changed("".into());
    app.invoke_open_settings();
    click(&windows.main, 360.0, 500.0);
    type_key(&windows.main, "a");
    assert_eq!(
        app.get_search_query(),
        "a",
        "气泡关闭后打字应当仍进到查询词里（焦点不能落空）"
    );
    assert_open_shot(&windows.main, "search-after-popup");
}

#[test]
fn 有内容时保持展开() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());
    app.invoke_open_settings();
    assert_open_shot(&windows.main, "search-kept");
}

#[test]
fn 输入框里按退出键时收起搜索栏() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    open_by_icon(&windows.main, "search-before-esc");
    windows.main.dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Escape.into(),
    });
    let shot = panel_shot(&windows.main, "search-esc", true);
    let field = field_pixels(&shot);
    assert_eq!(
        field, 0,
        "内容为空时按 Esc 搜索栏应当收起，实际 {field} 个输入框底色像素"
    );
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收起后打字应当仍能进查询词");
}

#[test]
fn 面板上按退出键先收搜索栏() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows) = panel(dir.path());

    app.set_search_open(true);
    assert!(
        super::dispatch(|st| st.handle_esc()).expect("面板应当已初始化"),
        "搜索栏展开时 Esc 应当先被搜索栏消费"
    );
    assert!(!app.get_search_open(), "Esc 之后搜索栏应当收起");
    assert!(
        !super::dispatch(|st| st.handle_esc()).expect("面板应当已初始化"),
        "搜索栏收起后 Esc 才是原来的行为（隐藏面板）"
    );
}

#[test]
fn 单击面板空白处收回成图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    // 只放 3 个条目，第一行以下全是网格空白
    let (app, windows) = panel_of(dir.path(), &super::test_support::layout_with(3));

    open_by_icon(&windows.main, "search-before-blank");
    click(&windows.main, 360.0, 300.0);
    let shot = panel_shot(&windows.main, "search-after-blank", true);
    assert_eq!(field_pixels(&shot), 0, "单击空白处后搜索栏应当收回");
    assert!(icon_pixels(&shot) > 8, "收回后放大镜图标应当回到原位");
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收回后打字应当仍进到查询词里");
}

/// 有内容时搜索结果覆盖层会盖住网格并吃掉点击，所以要点标签条带的空白处来测
#[test]
fn 有内容时单击空白处不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    assert!(app.get_search_open(), "前置：单击图标后展开状态应当为真");
    app.set_search_query("x".into());
    app.invoke_search_query_changed("x".into());
    click(&windows.main, 406.0, 26.0);
    assert_open_shot(&windows.main, "search-blank-with-query");
    assert_eq!(app.get_search_query(), "x");
    // 展开状态若被置假，用户随后清空查询词时搜索栏会立刻消失
    assert!(
        app.get_search_open(),
        "有内容时单击空白处不应把展开状态置假"
    );
}

#[test]
fn 单击条带空白处收回成图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    open_by_icon(&windows.main, "search-before-strip");
    // 展开后输入框占 424..664、条带只剩到 416；加号占 360..396，406 才落在条带空白里
    click(&windows.main, 406.0, 26.0);
    let shot = panel_shot(&windows.main, "search-after-strip", true);
    assert_eq!(field_pixels(&shot), 0, "单击条带空白处后搜索栏应当收回");
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收回后打字应当仍进到查询词里");
}

/// 起点必须在条带空白（加号右缘 396 到条带末端约 407 之间），点在 500 会落进输入框
#[test]
fn 拖动条带后松手不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    open_by_icon(&windows.main, "search-before-strip-drag");
    let position = LogicalPosition::new(402.0, 26.0);
    let to = LogicalPosition::new(340.0, 26.0);
    windows.main.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    windows
        .main
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    windows.main.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    assert_open_shot(&windows.main, "search-after-strip-drag");
    assert_eq!(app.get_search_query(), "");
}

/// 先产生一次悬停移动再原地单击；同时跑不可滚动的 3 条目与可滚动的 64 条目两种网格
#[test]
fn 鼠标移向网格空白悬停后再单击收回() {
    install_platform();
    for (label, layout) in [
        ("grid3", super::test_support::layout_with(3)),
        ("grid64", sample_layout_many(TabBarPos::Top, 64)),
    ] {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows) = panel_of(dir.path(), &layout);
        click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
        assert!(app.get_search_open(), "前置：点击放大镜后应当展开");

        move_pointer(&windows.main, 360.0, 300.0);
        press_at(&windows.main, 360.0, 300.0);
        release_at(&windows.main, 360.0, 300.0);
        assert_collapsed_with_focus(&app, &windows.main, label);
    }
}

#[test]
fn 网格空白按下后微动一像素仍收回() {
    install_platform();
    for (label, layout) in [
        ("grid3-jitter", super::test_support::layout_with(3)),
        ("grid64-jitter", sample_layout_many(TabBarPos::Top, 64)),
    ] {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows) = panel_of(dir.path(), &layout);
        click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);

        move_pointer(&windows.main, 360.0, 300.0);
        press_at(&windows.main, 360.0, 300.0);
        move_pointer(&windows.main, 361.0, 300.0);
        release_at(&windows.main, 361.0, 300.0);
        assert_collapsed_with_focus(&app, &windows.main, label);
    }
}

/// 402 → 404 的微动终点仍在条带内，不能滑进输入框区域
#[test]
fn 条带空白按下后微动仍收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());
    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);

    move_pointer(&windows.main, 402.0, 26.0);
    press_at(&windows.main, 402.0, 26.0);
    move_pointer(&windows.main, 404.0, 26.0);
    release_at(&windows.main, 404.0, 26.0);
    assert_collapsed_with_focus(&app, &windows.main, "strip-jitter");
}

/// 顶部栏不在 tab-pan 内的缝隙与内边距（落在顶层 WindowMoveArea 上），单击也要收回
#[test]
fn 单击顶部栏其它空白区域收回() {
    install_platform();
    for (label, x) in [
        ("gap-search-settings", 668.0),
        ("gap-strip-search", 414.0),
        ("top-pad-left", 6.0),
        ("top-pad-right", 714.0),
    ] {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows) = panel(dir.path());
        click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);

        click(&windows.main, x, 26.0);
        assert_collapsed_with_focus(&app, &windows.main, label);
    }
}

#[test]
fn 有内容时悬停微动点击空白不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());
    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());

    for (x, y) in [(406.0, 26.0), (360.0, 300.0)] {
        move_pointer(&windows.main, x, y);
        press_at(&windows.main, x, y);
        move_pointer(&windows.main, x + 1.0, y);
        release_at(&windows.main, x + 1.0, y);
    }
    assert_open_shot(&windows.main, "search-nonempty-blank-moved");
    assert!(app.get_search_open(), "有内容时展开状态不能被置假");
    assert_eq!(app.get_search_query(), "wx");
}

#[test]
fn 按住拖动网格空白后松手不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());
    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    assert!(app.get_search_open(), "前置：搜索栏应当已展开");

    move_pointer(&windows.main, 360.0, 400.0);
    press_at(&windows.main, 360.0, 400.0);
    for y in [390.0, 380.0, 360.0, 320.0] {
        move_pointer(&windows.main, 360.0, y);
    }
    release_at(&windows.main, 360.0, 320.0);

    assert_open_shot(&windows.main, "search-after-grid-drag");
    assert!(app.get_search_open(), "拖动松手后展开状态应保持为真");
    assert_eq!(app.get_search_query(), "");
}

/// 移超窗口拖动阈值后 WindowMoveArea 会拦截并发 cancel，再拖回原点松手也属于拖动手势，不能当单击收回。
/// (414, 26) 在条带右缘与搜索框左缘之间的空白里，拖回原处松手不会落进输入框。
#[test]
fn 顶部栏空白按住拖出阈值再拖回松手不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());
    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    assert!(app.get_search_open(), "前置：搜索栏应当已展开");

    move_pointer(&windows.main, 414.0, 26.0);
    press_at(&windows.main, 414.0, 26.0);
    move_pointer(&windows.main, 414.0, 40.0);
    move_pointer(&windows.main, 414.0, 26.0);
    release_at(&windows.main, 414.0, 26.0);

    assert_open_shot(&windows.main, "search-after-topbar-drag-back");
    assert!(app.get_search_open(), "拖出阈值再拖回后展开状态应保持为真");
}
