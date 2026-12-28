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
    build_panel, count_pixels, install_platform, panel_shot, sample_layout_many, show_window,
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

/// 把鼠标移到面板坐标 (x, y)（模拟真实鼠标移动过去时的悬停事件）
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

/// 在面板坐标 (x, y) 处单击一次：先移过去再按下松开（与真实鼠标一致，不含按下后的微动）
fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    move_pointer(window, x, y);
    press_at(window, x, y);
    release_at(window, x, y);
}

/// 断言当前搜索栏已收回成图标：像素上输入框消失、放大镜回来，且焦点回到面板可继续打字搜索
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

/// 断言截图中搜索输入框已展开（底色像素 > 2000），返回截图供后续像素检查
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

/// 点击放大镜图标展开搜索，并断言展开像素条件
fn open_by_icon(window: &MinimalSoftwareWindow, name: &str) {
    click(window, ICON_CENTER.0, ICON_CENTER.1);
    assert_open_shot(window, name);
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

/// b. 单击放大镜图标后输入框出现，并且展开后查询词仍可双向赋值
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
    // 展开后占位文字在（占位用 text-dim 画），输入框确实拿到键盘焦点时它会被真文字顶掉
    let placeholder_before = placeholder_pixels(&shot);

    // 界面 → 状态：展开后仍能打字进查询词
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "展开后打字应当进到查询词里");
    // 状态 → 界面：查询词写回后输入框里的内容跟着变（占位文字消失）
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

/// c. 焦点不在输入框时直接打字，搜索栏也要展开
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
    assert_open_shot(&windows.main, "search-after-popup");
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
    assert_open_shot(&windows.main, "search-kept");
}

/// f. 焦点在输入框里时按 Esc（内容为空）：先收搜索栏，并把焦点还给面板的 Esc 处理域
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

    open_by_icon(&windows.main, "search-before-blank");
    click(&windows.main, 360.0, 300.0);
    let shot = panel_shot(&windows.main, "search-after-blank", true);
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
    assert_open_shot(&windows.main, "search-blank-with-query");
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

    open_by_icon(&windows.main, "search-before-strip");
    // 搜索栏展开时输入框占 x 424..664，条带只剩 12..416；加号按钮在 360..396，
    // 它右边到条带末尾（416）这一小段才是条带空白
    click(&windows.main, 406.0, 26.0);
    let shot = panel_shot(&windows.main, "search-after-strip", true);
    assert_eq!(field_pixels(&shot), 0, "单击条带空白处后搜索栏应当收回");
    type_key(&windows.main, "a");
    assert_eq!(app.get_search_query(), "a", "收回后打字应当仍进到查询词里");
}

/// k. 在条带空白上按住拖动再松手不是单击：搜索栏不该跟着收回。
/// 展开后输入框占 x 424..664，条带空白在加号（360..396）右缘到条带末端（约 407）之间，不能点 500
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

/// l. 鼠标从图标移向网格空白（产生悬停 move）后原地单击：空查询必须收回且焦点可打字。
/// 同时覆盖网格不可滚动（3 条目）与可滚动（64 条目）。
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

/// m. 按下与松开之间有 1px 抖动（低于滚动/窗口移动阈值）：仍算单击空白，应当收回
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

/// n. 条带空白带微动单击：加号右侧到条带末端之间（402 → 404，仍在条带内）应当收回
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

/// o. 顶部栏其它空白区域：搜索框与设置按钮间隙（668）、条带与输入框间隙（414）、左右内边距（6 / 714）
/// 这些位置不在 tab-pan 内，原本落在顶层 WindowMoveArea 上点不动；单击同样应当收回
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

/// p. 查询词非空时，带悬停 move 与微动的空白点击也不收回（点条带空白与网格搜索覆盖层都验证）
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

/// q. 真实按住拖动网格空白（分步移动超滚动阈值后松手）不应误收回搜索栏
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

/// r. 顶部栏空白按住后一步移超窗口拖动阈值（外层 WindowMoveArea 直接拦截并发 cancel），
/// 再拖回原点松手：手势已算拖动，不能误收回。
/// 落点 (414,26) 在条带右缘与搜索框左缘之间的空白里，来回后松手仍落在同一空白上。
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
