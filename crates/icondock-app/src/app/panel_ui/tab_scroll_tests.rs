//! 标签栏横向滚动与标签拖动回归测试。
//! 手算坐标的 Rectangle 视口必须给 Flickable 显式写 `content-width`（标签条带已改为 `interactive: false`
//! 自管滚轮与手势，空白拖动交给 WindowMoveArea 移动窗口），这里锁用户可见行为。

use icondock_core::layout_ops;
use icondock_core::model::{IdGenerator, Layout, Panel, Settings, TabBarPos};
use slint::platform::software_renderer::PremultipliedRgbaColor;
use slint::{Model, SharedPixelBuffer};

use super::grid::{TAB_CHIP_W, TAB_GAP, TAB_PAD};
use super::snapshots::{
    build_panel, draw_stable, install_platform, select_tab, show_window, PanelWindows,
    PANEL_HEIGHT, PANEL_WIDTH,
};
use crate::App;

/// 样例的用户分页数（标签栏里另有一个固定的"系统工具"）
const USER_TABS: usize = 12;
/// 标签栏里的标签总数
const TAB_COUNT: usize = USER_TABS + 1;
/// 芯片的步进：宽加间距
const STEP: f32 = TAB_CHIP_W + TAB_GAP;
const CHIP_ROW_Y: u32 = 26;
/// 前两个标签间隙的中点（面板坐标）：滚轮与空白拖动的落点，避开标签自身的 TouchArea
const GAP_X: f32 = TAB_PAD + TAB_CHIP_W + TAB_GAP / 2.0;

/// 分页名短且互不相同，分页内容留空，免得标签栏之外的东西污染逐像素比较
fn layout_many_tabs(user_tabs: usize) -> Layout {
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    layout.panel = Panel {
        tab_bar: TabBarPos::Top,
        icon_size: 64,
    };
    for i in 0..user_tabs {
        let tab = layout_ops::create_tab(&mut layout, &mut ids);
        layout_ops::rename_tab(&mut layout, &tab, format!("页{}", i + 1)).expect("改名不应失败");
    }
    layout
}

fn build(user_tabs: usize) -> (tempfile::TempDir, App, PanelWindows) {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(
        dir.path(),
        &layout_many_tabs(user_tabs),
        &Settings::default(),
        &[],
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    (dir, app, windows)
}

fn chip_content_left(i: usize) -> f32 {
    i as f32 * STEP
}

fn chip_panel_left(i: usize, offset: f32) -> f32 {
    TAB_PAD + chip_content_left(i) - offset
}

fn shot(windows: &PanelWindows) -> SharedPixelBuffer<PremultipliedRgbaColor> {
    draw_stable(&windows.main, "标签条带", PANEL_WIDTH, PANEL_HEIGHT)
}

fn scroll_at(windows: &PanelWindows, x: f32, delta_x: f32, delta_y: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(x, CHIP_ROW_Y as f32),
            delta_x,
            delta_y,
        });
}

fn scroll(windows: &PanelWindows, delta_x: f32, delta_y: f32) {
    scroll_at(windows, GAP_X, delta_x, delta_y);
}

fn move_pointer(windows: &PanelWindows, x: f32, y: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
}

fn press(windows: &PanelWindows, x: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: slint::LogicalPosition::new(x, CHIP_ROW_Y as f32),
            button: slint::platform::PointerEventButton::Left,
        });
}

fn release(windows: &PanelWindows, x: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(x, CHIP_ROW_Y as f32),
            button: slint::platform::PointerEventButton::Left,
        });
}

/// 取窗口原始画面（未加快照边距）里的像素
fn raw_pixel(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x: u32,
    y: u32,
) -> PremultipliedRgbaColor {
    buffer.as_slice()[(y * buffer.width() + x) as usize]
}

fn panel_base(buffer: &SharedPixelBuffer<PremultipliedRgbaColor>) -> PremultipliedRgbaColor {
    raw_pixel(buffer, 360, 3)
}

fn differs(a: PremultipliedRgbaColor, b: PremultipliedRgbaColor) -> bool {
    (i32::from(a.red) - i32::from(b.red)).abs() >= 4
        || (i32::from(a.green) - i32::from(b.green)).abs() >= 4
        || (i32::from(a.blue) - i32::from(b.blue)).abs() >= 4
}

/// 在 y=26 一行里找与面板底色不同的像素跨度；芯片有底（悬停或选中）时才量得到
fn fill_span(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x0: u32,
    x1: u32,
) -> Option<(u32, u32)> {
    let base = panel_base(buffer);
    let mut first = None;
    let mut last = None;
    for x in x0..x1 {
        if differs(raw_pixel(buffer, x, CHIP_ROW_Y), base) {
            first.get_or_insert(x);
            last = Some(x);
        }
    }
    first.zip(last)
}

/// 只在第 `i` 个芯片预期位置左右各扩 6px 内量跨度，避免扫进相邻芯片
fn chip_span(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    i: usize,
    offset: f32,
) -> Option<(u32, u32)> {
    let left = chip_panel_left(i, offset);
    let x0 = (left - 6.0).max(0.0) as u32;
    let x1 = (left + TAB_CHIP_W + 6.0).min(PANEL_WIDTH as f32) as u32;
    fill_span(buffer, x0, x1)
}

fn diff_pixels(
    a: &SharedPixelBuffer<PremultipliedRgbaColor>,
    b: &SharedPixelBuffer<PremultipliedRgbaColor>,
) -> usize {
    assert_eq!(a.width(), b.width(), "两张图的宽应当一致");
    assert_eq!(a.height(), b.height(), "两张图的高应当一致");
    a.as_slice()
        .iter()
        .zip(b.as_slice())
        .filter(|(p, q)| {
            p.alpha != q.alpha || p.red != q.red || p.green != q.green || p.blue != q.blue
        })
        .count()
}

fn strip_right(app: &App) -> f32 {
    TAB_PAD + app.get_tab_strip_width()
}

#[test]
fn 十二个分页时芯片保持完整宽度且等距排列() {
    let (_dir, app, windows) = build(USER_TABS);
    let strip = app.get_tab_strip_width();
    let content = app.get_tab_strip_content_width();
    assert!(
        content > strip,
        "搭建前提：13 个标签必须超出条带宽度（内容 {content}，条带 {strip}）"
    );
    assert_eq!(app.get_tab_strip_offset(), 0.0, "初始不该有偏移");

    // 悬停哪枚量哪枚，只量没超出条带右缘的芯片
    let mut measured = 0;
    for i in 0..TAB_COUNT {
        let left = chip_panel_left(i, 0.0);
        if left + TAB_CHIP_W > strip_right(&app) {
            break;
        }
        move_pointer(&windows, left + TAB_CHIP_W / 2.0, CHIP_ROW_Y as f32);
        let buffer = shot(&windows);
        let (first, last) =
            chip_span(&buffer, i, 0.0).unwrap_or_else(|| panic!("第 {i} 个芯片悬停后应当亮起底色"));
        let width = (last - first + 1) as f32;
        assert!(
            (first as f32 - left).abs() <= 2.0,
            "第 {i} 个芯片的左边界应当在 {left}，实际 {first}"
        );
        assert!(
            (width - TAB_CHIP_W).abs() <= 3.0,
            "第 {i} 个芯片应当保持完整宽度 {TAB_CHIP_W}，实际 {width}"
        );
        measured += 1;
    }
    assert!(
        measured >= 3,
        "搭建前提：条带里至少要放得下三个完整芯片，实际量到 {measured} 个"
    );
}

#[test]
fn 条带滚到最右时第一个标签滚出可视区最后一个完整可见() {
    let (_dir, app, windows) = build(USER_TABS);
    let strip = app.get_tab_strip_width();
    let max_offset = app.get_tab_strip_content_width() - strip;

    scroll(&windows, 0.0, -100_000.0);
    let offset = app.get_tab_strip_offset();
    assert!(
        (offset - max_offset).abs() <= 0.5,
        "滚到底的偏移应当是内容宽减条带宽 {max_offset}，实际 {offset}"
    );

    assert!(
        chip_panel_left(0, offset) + TAB_CHIP_W <= TAB_PAD,
        "滚到最右时第一个标签应当整体滚出可视区（它的右边界在 {}）",
        chip_panel_left(0, offset) + TAB_CHIP_W
    );
    let last = TAB_COUNT - 1;
    assert!(
        chip_panel_left(last, offset) >= TAB_PAD
            && chip_panel_left(last, offset) + TAB_CHIP_W <= TAB_PAD + strip,
        "最后一个标签应当完整落在条带里（左 {}，条带 {}..{}）",
        chip_panel_left(last, offset),
        TAB_PAD,
        TAB_PAD + strip
    );

    move_pointer(
        &windows,
        chip_panel_left(last, offset) + TAB_CHIP_W / 2.0,
        CHIP_ROW_Y as f32,
    );
    let buffer = shot(&windows);
    let (first, end) =
        chip_span(&buffer, last, offset).expect("滚到最右后最后一个标签应当量得到底色");
    assert!(
        first as f32 >= TAB_PAD - 2.0 && end as f32 <= strip_right(&app) + 2.0,
        "最后一个标签的底色应当整根落在条带里，实际 {first}..{end}"
    );
    assert!(
        (end - first + 1) as f32 >= TAB_CHIP_W - 3.0,
        "最后一个标签应当保持完整宽度，实际 {}",
        end - first + 1
    );
}

#[test]
fn 滚轮落在条带上折算成横向偏移() {
    let (_dir, app, windows) = build(USER_TABS);
    let before = shot(&windows);

    scroll(&windows, 0.0, -120.0);
    let after = shot(&windows);
    assert!(
        (app.get_tab_strip_offset() - 120.0).abs() <= 0.5,
        "纵向滚轮 -120 应当折算成横向偏移 120，实际 {}",
        app.get_tab_strip_offset()
    );
    let changed = diff_pixels(&before, &after);
    assert!(
        changed > 100,
        "滚轮后标签栏的画面应当发生实质变化，实际只差 {changed} 个像素"
    );

    scroll(&windows, 60.0, 0.0);
    assert!(
        (app.get_tab_strip_offset() - 180.0).abs() <= 0.5,
        "横向滚轮 60 应当再向右 60，实际 {}",
        app.get_tab_strip_offset()
    );

    scroll(&windows, -180.0, 0.0);
    let back = shot(&windows);
    assert_eq!(app.get_tab_strip_offset(), 0.0, "往回滚应当回到原点");
    assert_eq!(
        diff_pixels(&before, &back),
        0,
        "滚回原点后画面应当与最初逐像素一致"
    );

    // 滚轮悬在标签芯片本身上时事件穿透到条带，也要能滚
    scroll_at(&windows, TAB_PAD + TAB_CHIP_W / 2.0, 0.0, -60.0);
    assert!(
        (app.get_tab_strip_offset() - 60.0).abs() <= 0.5,
        "悬在标签上滚轮也应当折算成横向偏移 60，实际 {}",
        app.get_tab_strip_offset()
    );
}

#[test]
fn 内容不超宽时滚轮不动画面() {
    let (_dir, app, windows) = build(1);
    let strip = app.get_tab_strip_width();
    assert!(
        app.get_tab_strip_content_width() <= strip,
        "搭建前提：一个分页不该超出条带宽度（内容 {}，条带 {strip}）",
        app.get_tab_strip_content_width()
    );

    let before = shot(&windows);
    scroll(&windows, 0.0, -120.0);
    let after = shot(&windows);
    assert_eq!(
        app.get_tab_strip_offset(),
        0.0,
        "内容不超宽时滚轮不该改变偏移"
    );
    assert_eq!(
        diff_pixels(&before, &after),
        0,
        "内容不超宽时滚轮不该改变画面"
    );
}

#[test]
fn 条带空白处按下拖动不平移条带() {
    let (_dir, app, windows) = build(USER_TABS);

    let before = shot(&windows);
    press(&windows, GAP_X);
    move_pointer(&windows, GAP_X - 100.0, CHIP_ROW_Y as f32);
    release(&windows, GAP_X - 100.0);

    assert_eq!(
        app.get_tab_strip_offset(),
        0.0,
        "拖动空白交给窗口移动，条带偏移不该变化，实际 {}",
        app.get_tab_strip_offset()
    );
    // 松手点落在芯片上会留悬停底，先挪回间隙再比画面
    move_pointer(&windows, GAP_X, CHIP_ROW_Y as f32);
    assert_eq!(
        diff_pixels(&before, &shot(&windows)),
        0,
        "拖动空白不该改变画面"
    );
}

#[test]
fn 条带已滚动时拖动标签排序落点算对且条带不滑() {
    let (_dir, app, windows) = build(USER_TABS);
    scroll(&windows, 0.0, -(2.0 * STEP));
    let offset = app.get_tab_strip_offset();
    assert!(
        (offset - 2.0 * STEP).abs() <= 0.5,
        "搭建前提：条带应当滚到 232，实际 {offset}"
    );

    let moves = std::rc::Rc::new(std::cell::Cell::new(None::<(i32, i32)>));
    let hits = moves.clone();
    app.on_tab_move_requested(move |from, to| hits.set(Some((from, to))));

    // 落点按内容坐标算：232 + (250 - 12) = 470，470 / 116 = 4；若多减一次首端留白 TAB_PAD 会错算成 3
    let press_x = chip_panel_left(2, offset) + TAB_CHIP_W / 2.0;
    let drop_x = 250.0;
    press(&windows, press_x);
    move_pointer(&windows, drop_x, CHIP_ROW_Y as f32);
    assert_eq!(
        app.get_tab_strip_offset(),
        offset,
        "拖动标签期间条带不该跟着滑"
    );
    release(&windows, drop_x);

    assert_eq!(
        moves.get(),
        Some((2, 4)),
        "条带滚动后拖动标签的落点应当按内容坐标算成 4"
    );
    assert_eq!(
        app.get_tab_strip_offset(),
        offset,
        "松手之后条带的偏移也不该变"
    );
}

#[test]
fn 切到视野外的分页后该分页的芯片完整出现在可视区() {
    let (_dir, app, windows) = build(USER_TABS);
    let strip = app.get_tab_strip_width();
    let last = TAB_COUNT - 1;
    assert!(
        chip_panel_left(last, 0.0) + TAB_CHIP_W > TAB_PAD + strip,
        "搭建前提：最后一个分页初始必须在视野之外"
    );

    select_tab(&app, last as i32, &[]);
    // 自动滚动的 changed 回调要等界面元素树更新时才执行，必须画一遍才生效
    let _ = shot(&windows);
    let offset = app.get_tab_strip_offset();
    assert!(offset > 0.0, "切到视野外的分页应当把条带滚过去");
    assert!(
        chip_content_left(last) >= offset - 0.5,
        "该芯片的左边界应当在可视区内（内容坐标 {}，可视区从 {offset} 起）",
        chip_content_left(last)
    );
    assert!(
        chip_content_left(last) + TAB_CHIP_W <= offset + strip + 0.5,
        "该芯片的右边界应当在可视区内（内容坐标 {}，可视区到 {} 止）",
        chip_content_left(last) + TAB_CHIP_W,
        offset + strip
    );

    let buffer = shot(&windows);
    let (first, end) = chip_span(&buffer, last, offset).expect("切过去的分页应当有选中底");
    assert!(
        (end - first + 1) as f32 >= TAB_CHIP_W - 3.0,
        "切过去的分页应当完整可见，实际量到 {} 宽（{first}..{end}）",
        end - first + 1
    );
}

// ---- 以下走真实的 on_tab_move_requested 与完整手势，核对内存布局、界面模型、磁盘三处一致 ----

/// 第 `i` 个 UI 标签（0 为系统工具）在面板坐标系里的中心 x
fn chip_center_x(app: &App, i: usize) -> f32 {
    chip_panel_left(i, app.get_tab_strip_offset()) + TAB_CHIP_W / 2.0
}

fn layout_tab_names() -> Vec<String> {
    super::dispatch(|st| st.layout.tabs.iter().map(|t| t.name.clone()).collect()).unwrap()
}

fn ui_tab_names(app: &App) -> Vec<String> {
    let model = app.get_tabs();
    (0..model.row_count())
        .map(|i| slint::Model::row_data(&model, i).unwrap().name.to_string())
        .collect()
}

fn persisted_tab_names(dir: &std::path::Path) -> Vec<String> {
    icondock_core::storage::load_layout(dir)
        .expect("读落盘布局不应失败")
        .into_value()
        .tabs
        .into_iter()
        .map(|t| t.name)
        .collect()
}

/// 每步移动后画一帧模拟真机渲染间隔，让拖动状态有机会在帧间推进
fn drag_steps(windows: &PanelWindows, x0: f32, x1: f32, y: f32, steps: usize) {
    for s in 1..=steps {
        let x = x0 + (x1 - x0) * (s as f32 / steps as f32);
        move_pointer(windows, x, y);
        let _ = shot(windows);
    }
}

fn assert_orders(app: &App, dir: &std::path::Path, expected_user: &[&str]) {
    let expected_layout: Vec<String> = expected_user.iter().map(|s| s.to_string()).collect();
    let mut expected_ui = vec!["系统工具".to_string()];
    expected_ui.extend(expected_layout.iter().cloned());
    assert_eq!(layout_tab_names(), expected_layout, "layout.tabs 顺序不符");
    assert_eq!(ui_tab_names(app), expected_ui, "界面 tabs 模型顺序不符");
    assert_eq!(
        persisted_tab_names(dir),
        expected_layout,
        "落盘 tabs 顺序不符"
    );
    assert!(
        !app.get_tab_drag_active(),
        "松手后 tab-drag-active 必须为 false（拖动变淡与落点高亮都随它复位）"
    );
}

#[test]
fn 顶部标签多步拖动换位后三层顺序一致且松手复位() {
    // 各场景都从 [页1, 页2, 页3, 页4]（UI 下标 1..=4）出发
    let (dir, app, windows) = build(4);
    assert!(
        strip_right(&app) > chip_center_x(&app, 4) + 10.0,
        "搭建前提：最后一枚普通标签中心应在条带可视区内"
    );
    let from_x = chip_center_x(&app, 1);
    let to_x = chip_center_x(&app, 3);
    press(&windows, from_x);
    let _ = shot(&windows);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 10);
    assert!(
        app.get_tab_drag_active(),
        "拖动超阈值后 tab-drag-active 应为 true"
    );
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页2", "页3", "页1", "页4"]);

    let (dir, app, windows) = build(4);
    let from_x = chip_center_x(&app, 3);
    let to_x = chip_center_x(&app, 1);
    press(&windows, from_x);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 10);
    assert!(
        app.get_tab_drag_active(),
        "左移超阈值后 tab-drag-active 应为 true"
    );
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页3", "页1", "页2", "页4"]);

    let (dir, app, windows) = build(4);
    let from_x = chip_center_x(&app, 1);
    let to_x = chip_center_x(&app, 4);
    press(&windows, from_x);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 10);
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页2", "页3", "页4", "页1"]);

    let (dir, app, windows) = build(4);
    let from_x = chip_center_x(&app, 2);
    let last_right = chip_panel_left(4, app.get_tab_strip_offset()) + TAB_CHIP_W - 4.0;
    press(&windows, from_x);
    drag_steps(&windows, from_x, last_right, CHIP_ROW_Y as f32, 10);
    release(&windows, last_right);
    assert_orders(&app, dir.path(), &["页1", "页3", "页4", "页2"]);
}

#[test]
fn 系统工具标签固定第一不可拖且普通标签拖到它上面落在第一普通位() {
    let (dir, app, windows) = build(4);
    let sys_x = chip_center_x(&app, 0);
    press(&windows, sys_x);
    drag_steps(
        &windows,
        sys_x,
        chip_center_x(&app, 2),
        CHIP_ROW_Y as f32,
        6,
    );
    assert!(
        !app.get_tab_drag_active(),
        "系统工具标签固定不可拖，拖动它时不应进入 tab-drag-active"
    );
    release(&windows, chip_center_x(&app, 2));
    assert_orders(&app, dir.path(), &["页1", "页2", "页3", "页4"]);

    let from_x = chip_center_x(&app, 3);
    press(&windows, from_x);
    drag_steps(&windows, from_x, sys_x, CHIP_ROW_Y as f32, 8);
    release(&windows, sys_x);
    assert_orders(&app, dir.path(), &["页3", "页1", "页2", "页4"]);
    assert_eq!(
        app.get_current_tab(),
        0,
        "未点选标签时当前页不应因排序被改掉"
    );
}

#[test]
fn 标签拖动被系统取消后复位且不污染下一次单击() {
    let (dir, app, windows) = build(4);
    let from_x = chip_center_x(&app, 1);
    let to_x = chip_center_x(&app, 2);

    press(&windows, from_x);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 8);
    assert!(app.get_tab_drag_active(), "前提：中断前已进入标签拖动状态");

    // PointerExited 让 TouchArea 收到 Cancel 并释放 grab，模拟系统中断手势
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    assert!(
        !app.get_tab_drag_active(),
        "拖动被 cancel 中断后 tab-drag-active 必须立即复位为 false"
    );
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页1", "页2", "页3", "页4"]);

    // 先画一帧推进时钟避开双击重命名判定，再验证干净单击只切页、不触发旧落点换位
    let _ = shot(&windows);
    let click_x = chip_center_x(&app, 1);
    press(&windows, click_x);
    release(&windows, click_x);
    assert_eq!(app.get_current_tab(), 1, "干净单击应当切到所点的分页");
    assert_orders(&app, dir.path(), &["页1", "页2", "页3", "页4"]);
}
