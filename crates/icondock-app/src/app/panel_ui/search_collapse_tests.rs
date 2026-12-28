//! 顶部标签栏的搜索入口：默认收起成一个放大镜图标，单击图标或直接打字才展开；
//! 展开后保持展开，内容为空时按 Esc 或单击面板空白处收回成图标。
//!
//! 断言全部落在画面上（像素）与 `search-query` 上，不碰实现细节。
//! 几何按面板逻辑宽 720、标签栏高 52 推：设置入口宽 36 贴右内边距 12，
//! 与搜索槽之间隔一个间距 8，所以搜索槽右缘在 x = 720 - 12 - 36 - 8 = 664。
//! 收起时图标按钮 36x36 占 x 628..664、y 8..44；展开后输入框 240x40 占 x 424..664、y 8..48。

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{LogicalPosition, Rgb8Pixel, SharedPixelBuffer};

use super::snapshots::{
    build_panel, count_pixels, install_platform, sample_layout_many, show_window, snapshot,
    PANEL_HEIGHT, PANEL_WIDTH,
};
use icondock_core::model::{Settings, TabBarPos, Theme};

/// 浅色主题下输入框的底色是纯白（`button`），面板底是 #f5f5f7：差 10 级，够分辨
fn is_field_white(p: Rgb8Pixel) -> bool {
    p.r >= 250 && p.g >= 250 && p.b >= 250
}

/// 浅色主题的 `text-dim`（#6e6e73）附近：放大镜的圆环与斜柄用它画
fn is_text_dim(p: Rgb8Pixel) -> bool {
    (p.r as i32 - 110).abs() <= 24
        && (p.g as i32 - 110).abs() <= 24
        && (p.b as i32 - 115).abs() <= 24
}

/// 搜索槽里输入框底色的像素数：展开时整片都是它，收起时一个都不该有
fn field_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 430, 12, 660, 44, is_field_white)
}

/// 图标按钮那 36x36 里朝 `text-dim` 的像素数：收起时放大镜在这里，展开后这里只有输入框的白底
fn icon_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 630, 10, 662, 42, is_text_dim)
}

/// 输入框里占位文字（`text-dim`）的像素数：有内容时占位不画
fn placeholder_pixels(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 430, 12, 660, 44, is_text_dim)
}

/// 在面板坐标 (x, y) 处单击一次
fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

/// 敲一个字符（不带修饰键）：焦点在输入框时进输入框，否则走面板的"打字即搜索"
fn type_key(window: &MinimalSoftwareWindow, text: &str) {
    window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
}

/// 收起时放大镜图标的中心
const ICON_CENTER: (f32, f32) = (646.0, 26.0);

/// 按给定布局搭一个浅色、顶部标签栏的面板并显示出来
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

/// 搭一个浅色、顶部标签栏的面板并显示出来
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

/// a. 默认状态：搜索输入框不显示，槽位上只有放大镜图标
#[test]
fn 默认收起只留放大镜图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, windows) = panel(dir.path());

    let shot = snapshot(
        &windows.main,
        "search-collapsed",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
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

/// b. 单击放大镜图标后输入框出现，并且展开后查询词仍可双向赋值
#[test]
fn 单击图标展开搜索栏且查询词仍可双向赋值() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let shot = snapshot(
        &windows.main,
        "search-opened",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let field = field_pixels(&shot);
    assert!(
        field > 2000,
        "单击图标后输入框应当展开，实际 {field} 个输入框底色像素"
    );
    // 展开后占位文字在（占位用 text-dim 画），输入框确实拿到键盘焦点时它会被真文字顶掉
    let placeholder_before = placeholder_pixels(&shot);

    // 界面 → 状态：展开后仍能打字进查询词
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "展开后打字应当进到查询词里");
    // 状态 → 界面：查询词写回后输入框里的内容跟着变（占位文字消失）
    let typed = snapshot(
        &windows.main,
        "search-typed-in-field",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let placeholder_after = placeholder_pixels(&typed);
    assert!(
        placeholder_after < placeholder_before,
        "打字进输入框后占位文字应当消失，实际 {placeholder_before} → {placeholder_after}"
    );
    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());
    assert_eq!(app.get_search_query(), "wx", "查询词应当可以双向赋值");
}

/// c. 焦点不在输入框时直接打字，搜索栏也要展开
#[test]
fn 直接打字展开搜索栏() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    windows
        .main
        .dispatch_event(WindowEvent::KeyPressed { text: "a".into() });
    let shot = snapshot(
        &windows.main,
        "search-typed",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let field = field_pixels(&shot);
    assert_eq!(app.get_search_query(), "a", "打字应当进到查询词里");
    assert!(
        field > 2000,
        "打字之后搜索栏应当展开，实际 {field} 个输入框底色像素"
    );
}

/// d. 设置气泡开过又关掉之后，打字即搜索照常可用。
/// 回归用例：搜索栏若在「失去焦点且内容为空」时收起，弹出物关闭后界面库把焦点还给已销毁的
/// 输入框，焦点落空，打字要到下次唤出面板才恢复。
#[test]
fn 设置气泡开关后打字仍可用() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    app.set_search_query("".into());
    app.invoke_search_query_changed("".into());
    // 设置气泡抢走键盘焦点；再点面板空白处把它关掉
    app.invoke_open_settings();
    click(&windows.main, 360.0, 500.0);
    type_key(&windows.main, "a");
    assert_eq!(
        app.get_search_query(),
        "a",
        "气泡关闭后打字应当仍进到查询词里（焦点不能落空）"
    );
    let shot = snapshot(
        &windows.main,
        "search-after-popup",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&shot) > 2000,
        "打字之后搜索栏应当展开，实际 {} 个输入框底色像素",
        field_pixels(&shot)
    );
}

/// e. 有内容时保持展开：没人点过图标（搜索入口是收起的），只要查询词非空就得展开，
/// 焦点被挪走也不收
#[test]
fn 有内容时保持展开() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());
    app.invoke_open_settings();
    let shot = snapshot(
        &windows.main,
        "search-kept",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let field = field_pixels(&shot);
    assert!(
        field > 2000,
        "有内容时搜索栏必须保持展开，实际 {field} 个输入框底色像素"
    );
}

/// f. 焦点在输入框里时按 Esc（内容为空）：先收搜索栏，并把焦点还给面板的 Esc 处理域
#[test]
fn 输入框里按退出键时收起搜索栏() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let opened = snapshot(
        &windows.main,
        "search-before-esc",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(field_pixels(&opened) > 2000, "单击图标后搜索栏应当先展开");
    windows.main.dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Escape.into(),
    });
    let shot = snapshot(&windows.main, "search-esc", true, PANEL_WIDTH, PANEL_HEIGHT);
    let field = field_pixels(&shot);
    assert_eq!(
        field, 0,
        "内容为空时按 Esc 搜索栏应当收起，实际 {field} 个输入框底色像素"
    );
    // 收起后焦点回到面板：打字即搜索照旧可用
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收起后打字应当仍能进查询词");
}

/// g. 焦点不在输入框时按 Esc：先收搜索栏（消费掉，不隐藏面板），再按一次才是原来的行为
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

/// h. 单击面板空白处（网格里没有任何条目的区域）：查询词为空时收回成图标
#[test]
fn 单击面板空白处收回成图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    // 只有 3 个条目：第一行以下整片都是空白
    let (app, windows) = panel_of(dir.path(), &super::test_support::layout_with(3));

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let opened = snapshot(
        &windows.main,
        "search-before-blank",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&opened) > 2000,
        "前置：单击图标后搜索栏应当先展开"
    );
    click(&windows.main, 360.0, 300.0);
    let shot = snapshot(
        &windows.main,
        "search-after-blank",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert_eq!(field_pixels(&shot), 0, "单击空白处后搜索栏应当收回");
    assert!(icon_pixels(&shot) > 8, "收回后放大镜图标应当回到原位");
    // 焦点不能落空：收回后打字即搜索照旧可用
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收回后打字应当仍进到查询词里");
}

/// i. 有内容时单击空白处不收回（用户在输入框里编辑，不能被点一下就收走）。
/// 有内容时搜索结果覆盖层盖住网格并接住鼠标事件，所以这里点的是标签条带的空白处。
#[test]
fn 有内容时单击空白处不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    // 先真的点开搜索（展开状态为真），再往里输入内容
    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    assert!(app.get_search_open(), "前置：单击图标后展开状态应当为真");
    app.set_search_query("x".into());
    app.invoke_search_query_changed("x".into());
    click(&windows.main, 406.0, 26.0);
    let shot = snapshot(
        &windows.main,
        "search-blank-with-query",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&shot) > 2000,
        "有内容时单击空白处不应收回，实际 {} 个输入框底色像素",
        field_pixels(&shot)
    );
    assert_eq!(app.get_search_query(), "x");
    // 展开状态本身也不能被置假：否则用户清空内容的那一刻搜索栏会立刻消失
    assert!(
        app.get_search_open(),
        "有内容时单击空白处不应把展开状态置假"
    );
}

/// j. 单击标签条带的空白处（标签与加号之后、搜索入口之前的空档）同样收回
#[test]
fn 单击条带空白处收回成图标() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let opened = snapshot(
        &windows.main,
        "search-before-strip",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&opened) > 2000,
        "前置：单击图标后搜索栏应当先展开"
    );
    // 搜索栏展开时输入框占 x 424..664，条带只剩 12..416；加号按钮在 360..396，
    // 它右边到条带末尾（416）这一小段才是条带空白
    click(&windows.main, 406.0, 26.0);
    let shot = snapshot(
        &windows.main,
        "search-after-strip",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert_eq!(field_pixels(&shot), 0, "单击条带空白处后搜索栏应当收回");
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收回后打字应当仍进到查询词里");
}

/// k. 在条带上按住拖动再松手不是单击：条带平移了，搜索栏不该跟着收回
#[test]
fn 拖动条带后松手不收回() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows) = panel(dir.path());

    click(&windows.main, ICON_CENTER.0, ICON_CENTER.1);
    let opened = snapshot(
        &windows.main,
        "search-before-strip-drag",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&opened) > 2000,
        "前置：单击图标后搜索栏应当先展开"
    );
    let position = LogicalPosition::new(500.0, 26.0);
    let to = LogicalPosition::new(430.0, 26.0);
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
    let shot = snapshot(
        &windows.main,
        "search-after-strip-drag",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    assert!(
        field_pixels(&shot) > 2000,
        "拖动条带后松手不应收回搜索栏，实际 {} 个输入框底色像素",
        field_pixels(&shot)
    );
    assert_eq!(app.get_search_query(), "");
}
