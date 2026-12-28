//! 顶部标签栏的横向滚动行为回归测试。
//!
//! 根因与面板网格同源：Slint 1.19 的 `Flickable` 不显式写 `content-width` 时，
//! 自动算法只合并布局类型的子元素；标签条带的视口是手算坐标的 `Rectangle`，
//! 不算数，内容宽恒等于自身宽，滚轮与拖动都被当成无事可做。
//! 这里锁的是用户能观察到的行为：分页多到放不下时芯片不被挤压、滚得动、
//! 按下拖动空白交给窗口移动（条带自身不平移）、纵向滚轮折算成横向、
//! 标签拖动排序照常可用、切到视野外的分页时自动滚到看得见。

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
/// 标签栏里芯片那一行的中线（面板坐标）：栏高 52、芯片高 36，上下各留 8
const CHIP_ROW_Y: u32 = 26;
/// 第一个与第二个标签之间的间隙中点（面板坐标）：滚轮与拖动都落在这里，
/// 避开标签自己的 TouchArea——它不接滚轮，被滚轮事件经过时会把悬停态清掉
const GAP_X: f32 = TAB_PAD + TAB_CHIP_W + TAB_GAP / 2.0;

/// 样例布局：顶部标签栏、64 像素档，一串名称短且互不相同的用户分页。
/// 分页本身是空的，标签栏之外的东西越少，逐像素比较越不会被别的元素污染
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

/// 搭一个面板并画稳。返回临时目录（保活）、面板与它的内存窗口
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

/// 第 `i` 个芯片在内容坐标系里的左边界（条带内容左端是 0）
fn chip_content_left(i: usize) -> f32 {
    i as f32 * STEP
}

/// 第 `i` 个芯片在面板坐标系里的左边界（条带左端在首端留白处，再减去滚动量）
fn chip_panel_left(i: usize, offset: f32) -> f32 {
    TAB_PAD + chip_content_left(i) - offset
}

/// 画一遍并返回原始画面
fn shot(windows: &PanelWindows) -> SharedPixelBuffer<PremultipliedRgbaColor> {
    draw_stable(&windows.main, "标签条带", PANEL_WIDTH, PANEL_HEIGHT)
}

/// 在面板 x 处发一次滚轮事件
fn scroll_at(windows: &PanelWindows, x: f32, delta_x: f32, delta_y: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(x, CHIP_ROW_Y as f32),
            delta_x,
            delta_y,
        });
}

/// 在条带的间隙里发一次滚轮事件
fn scroll(windows: &PanelWindows, delta_x: f32, delta_y: f32) {
    scroll_at(windows, GAP_X, delta_x, delta_y);
}

/// 把鼠标挪到面板坐标 (x, y) 上：落在那里的芯片亮起悬停底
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

/// 原始渲染画面（不带快照输出的边距）里 (x,y) 处的像素
fn raw_pixel(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x: u32,
    y: u32,
) -> PremultipliedRgbaColor {
    buffer.as_slice()[(y * buffer.width() + x) as usize]
}

/// 面板底色的参考点：标签栏上缘、芯片带之外的空白
fn panel_base(buffer: &SharedPixelBuffer<PremultipliedRgbaColor>) -> PremultipliedRgbaColor {
    raw_pixel(buffer, 360, 3)
}

/// 两个预乘色是否明显不同（任一通道差 4 级以上）
fn differs(a: PremultipliedRgbaColor, b: PremultipliedRgbaColor) -> bool {
    (i32::from(a.red) - i32::from(b.red)).abs() >= 4
        || (i32::from(a.green) - i32::from(b.green)).abs() >= 4
        || (i32::from(a.blue) - i32::from(b.blue)).abs() >= 4
}

/// 芯片那一行（面板 y = 26）里，x0..x1 之间与面板底色不同的像素的左右边界。
/// 芯片亮着底（悬停或当前分页）时才量得到；没有则返回 None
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

/// 第 `i` 个芯片亮着底时的左右边界：只在它该在的位置附近扫，
/// 相邻芯片的文字与别的元素不会混进来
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

/// 两张原始渲染画面不同像素的个数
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

/// 条带可视区在面板坐标系里的右边界（不含）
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

    // 逐个悬停量可视区里放得下的芯片：左边界按"芯片宽加间距"等距推进，
    // 宽度始终是完整的芯片宽，谁也不挤谁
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

    // 一滚到底
    scroll(&windows, 0.0, -100_000.0);
    let offset = app.get_tab_strip_offset();
    assert!(
        (offset - max_offset).abs() <= 0.5,
        "滚到底的偏移应当是内容宽减条带宽 {max_offset}，实际 {offset}"
    );

    // 第一个标签整体滚出条带左缘，最后一个标签连同加号都还在条带里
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

    // 像素：悬停最后一个标签，量出来的填充整根落在条带内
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

    // 普通鼠标的纵向滚轮：向下滚 120 折算成条带向右 120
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

    // 横向滚轮（触控板）一并处理
    scroll(&windows, 60.0, 0.0);
    assert!(
        (app.get_tab_strip_offset() - 180.0).abs() <= 0.5,
        "横向滚轮 60 应当再向右 60，实际 {}",
        app.get_tab_strip_offset()
    );

    // 往回滚：偏移回到原点，画面与最初逐像素一致
    scroll(&windows, -180.0, 0.0);
    let back = shot(&windows);
    assert_eq!(app.get_tab_strip_offset(), 0.0, "往回滚应当回到原点");
    assert_eq!(
        diff_pixels(&before, &back),
        0,
        "滚回原点后画面应当与最初逐像素一致"
    );

    // 悬在标签上（它自己的 TouchArea 不接滚轮）时事件穿透到条带，照样能滚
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
    // 拖动空白已交给 WindowMoveArea 移动窗口，条带自身不再跟随平移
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
    // 松手点悬在第一个芯片上会亮起它的悬停底（既有视觉），先把鼠标挪回
    // 空白处消掉悬停，再比较画面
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
    // 滚到第三个标签（内容坐标 232）的左缘贴住条带左端
    scroll(&windows, 0.0, -(2.0 * STEP));
    let offset = app.get_tab_strip_offset();
    assert!(
        (offset - 2.0 * STEP).abs() <= 0.5,
        "搭建前提：条带应当滚到 232，实际 {offset}"
    );

    let moves = std::rc::Rc::new(std::cell::Cell::new(None::<(i32, i32)>));
    let hits = moves.clone();
    app.on_tab_move_requested(move |from, to| hits.set(Some((from, to))));

    // 在第三个标签中心按下，拖到第五个标签的范围里松手。落点按内容坐标算：
    // 232 + (250 - 12) = 470，470 / 116 = 4；算式里若还带着首端留白会算成 3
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
    // 界面侧的 changed 回调在元素树更新时执行：切换分页后画一遍，它才算数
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

    // 像素：切过去的分页整根芯片都量得到
    let buffer = shot(&windows);
    let (first, end) = chip_span(&buffer, last, offset).expect("切过去的分页应当有选中底");
    assert!(
        (end - first + 1) as f32 >= TAB_CHIP_W - 3.0,
        "切过去的分页应当完整可见，实际量到 {} 宽（{first}..{end}）",
        end - first + 1
    );
}

// ---- 以下为「标签长按/多步拖动换位」的真实回调端到端手势回归 ----
// 与上面只锁回调参数的假回调用例不同：这里保留 install_callbacks 的真实
// on_tab_move_requested，走完整 press → 多次 move → release（必要时注入中断），
// 同时核对 layout.tabs、界面 tabs 模型与磁盘布局三者顺序一致。

/// 第 `i` 个 UI 标签（0 为系统工具）当前在面板坐标系里的中心 x
fn chip_center_x(app: &App, i: usize) -> f32 {
    chip_panel_left(i, app.get_tab_strip_offset()) + TAB_CHIP_W / 2.0
}

/// 读当前 layout.tabs 的分页名（不含系统工具）
fn layout_tab_names() -> Vec<String> {
    super::dispatch(|st| st.layout.tabs.iter().map(|t| t.name.clone()).collect()).unwrap()
}

/// 读界面 tabs 模型的名字（含下标 0 的系统工具）
fn ui_tab_names(app: &App) -> Vec<String> {
    let model = app.get_tabs();
    (0..model.row_count())
        .map(|i| slint::Model::row_data(&model, i).unwrap().name.to_string())
        .collect()
}

/// 读磁盘落盘的分页名（不含系统工具）
fn persisted_tab_names(dir: &std::path::Path) -> Vec<String> {
    icondock_core::storage::load_layout(dir)
        .expect("读落盘布局不应失败")
        .into_value()
        .tabs
        .into_iter()
        .map(|t| t.name)
        .collect()
}

/// 分 steps 步把鼠标从 (x0, y) 挪到 (x1, y)，每步之间画一帧模拟真机渲染间隔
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
    // 各子场景独立建面板，都从 [页1, 页2, 页3, 页4]（UI 下标 1..=4）出发
    // 右移：第 1 个普通标签（UI 1，页1）拖到第 3 个普通标签中心（UI 3）
    let (dir, app, windows) = build(4);
    assert!(
        strip_right(&app) > chip_center_x(&app, 4) + 10.0,
        "搭建前提：最后一枚普通标签中心应在条带可视区内"
    );
    let from_x = chip_center_x(&app, 1);
    let to_x = chip_center_x(&app, 3);
    press(&windows, from_x);
    // 模拟长按片刻再起步
    let _ = shot(&windows);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 10);
    assert!(
        app.get_tab_drag_active(),
        "拖动超阈值后 tab-drag-active 应为 true"
    );
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页2", "页3", "页1", "页4"]);

    // 左移多格：第 3 个普通标签（UI 3，页3）往左拖到第 1 个普通标签中心（UI 1）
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

    // 拖到最末尾：页1（UI 1）拖到最后一枚用户标签（UI 4，页4）中心，页1 必须落在最后一格
    let (dir, app, windows) = build(4);
    let from_x = chip_center_x(&app, 1);
    let to_x = chip_center_x(&app, 4);
    press(&windows, from_x);
    drag_steps(&windows, from_x, to_x, CHIP_ROW_Y as f32, 10);
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页2", "页3", "页4", "页1"]);

    // 拖到最后一枚芯片右缘内侧（靠近加号一侧）：页2（UI 2）同样落在最后一格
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
    // 拖系统工具本身（UI 0）往右挪：根本不进入拖动态，顺序完全不变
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

    // 把页3（UI 3）拖到系统工具芯片中心（indicator 会算成 0）：应落在系统工具之后第一位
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

    // 注入窗口指针离开（winit Exit → Slint TouchArea 收 Cancel 并释放 grab）
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    assert!(
        !app.get_tab_drag_active(),
        "拖动被 cancel 中断后 tab-drag-active 必须立即复位为 false"
    );
    release(&windows, to_x);
    assert_orders(&app, dir.path(), &["页1", "页2", "页3", "页4"]);

    // 推进时钟避免双击重命名干扰，然后做一次干净单击：应切到该页且绝不触发旧落点换位
    let _ = shot(&windows);
    let click_x = chip_center_x(&app, 1);
    press(&windows, click_x);
    release(&windows, click_x);
    assert_eq!(app.get_current_tab(), 1, "干净单击应当切到所点的分页");
    assert_orders(&app, dir.path(), &["页1", "页2", "页3", "页4"]);
}
