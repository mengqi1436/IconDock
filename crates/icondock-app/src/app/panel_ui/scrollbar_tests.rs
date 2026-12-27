//! 列表滚动条的回归测试。
//!
//! 滚动修好之后画面还是老样子：静止时看不出下面还有内容，用户以为列表只有眼前
//! 这几条。这里锁的是"能从静止画面上看出能滚"：内容超出一屏时列表右缘出现常显
//! 滑块、滚到底滑块落到最底、内容不足一屏整根不画。面板网格与添加窗口各一套。
//! 滑块按颜色数像素：它是 `Theme.text-dim` 以 0.55 不透明度画在各自底色上，
//! 亮色主题下添加窗口白底混出 (175,175,178)，面板羊皮纸灰底（#f5f5f7）混出
//! (171,171,174)，取中心列（避开 3px 圆角的边缘两列）计数。
//! 轨道是同色打 0.18 的 2px 淡线，分滑块上下两段画（滑块半透明，整根垫在下面会透出来），
//! 同样按颜色数像素，锁住"轨道贯通滑块之外的整段"。

use slint::platform::software_renderer::PremultipliedRgbaColor;
use slint::platform::WindowEvent;
use slint::{LogicalPosition, Model, Rgb8Pixel, SharedPixelBuffer};

use super::grid::{CELL_NAME_AREA, GRID_PAD, GRID_SP, TAB_BAR_H};
use super::snapshots::{
    build_panel, count_pixels, draw_stable, fill_icons_with, install_platform, sample_layout_many,
    sample_scan, select_tab, show_window, snapshot, ADD_HEIGHT, ADD_WIDTH, PANEL_HEIGHT,
    PANEL_WIDTH,
};
use icondock_core::model::{Display, Settings, TabBarPos, Target, Theme};
use icondock_core::platform::{LibrarySource, RgbaIcon, ScannedTarget};

/// 添加窗口滑块的期望色：text-dim #6e6e73 以 0.55 画在窗口白底（#ffffff）上
const ADD_THUMB: [u8; 3] = [175, 175, 178];
/// 网格滑块的期望色：text-dim #6e6e73 以 0.55 画在面板底（#f5f5f7）上
const GRID_THUMB: [u8; 3] = [171, 171, 174];

/// 滚动条只有 6px 宽、圆角 3px：左右两列是圆角边缘，中间 4 列才是纯色。
/// 添加窗口滑块在 x 556..562（窗口内边距空白，条目右缘 556 之外），网格滑块
/// 在 x 700..706（内容区右缘 720 减网格内边距 20，条目右缘 700 之外）
const ADD_BAND: (u32, u32) = (557, 561);
const GRID_BAND: (u32, u32) = (701, 705);

/// 轨道的期望色：text-dim #6e6e73 以 0.18 画在各自底色上
const ADD_TRACK: [u8; 3] = [229, 229, 230];
const GRID_TRACK: [u8; 3] = [221, 221, 223];
/// 轨道是滑块正中并贯通视口高的 2px 淡线。没有它，静止画面里只有一段孤立的滑块
const ADD_TRACK_BAND: (u32, u32) = (558, 560);
const GRID_TRACK_BAND: (u32, u32) = (702, 704);

/// 网格每行的高：图标 64（样例档）+ 名称区 + 行距。
fn grid_row_step() -> f32 {
    64.0 + CELL_NAME_AREA + GRID_SP
}

/// 网格可视区的高：面板 520 减去顶部标签栏 52。
const GRID_VIEWPORT_H: f32 = PANEL_HEIGHT as f32 - TAB_BAR_H;

/// 纯色方块图标。
fn solid_icon(size: u32, rgb: [u8; 3]) -> RgbaIcon {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..size * size {
        pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    RgbaIcon::new(size, size, pixels)
}

/// 60 条「应用 NN」：3 列切 20 行，列表可视区只放得下 5 行，必须滚动才看得到全部
fn many_apps() -> Vec<ScannedTarget> {
    (0..60)
        .map(|i| ScannedTarget {
            target: Target::Url {
                url: format!("https://example.com/{i}"),
                display: Display::default(),
            },
            name: format!("应用 {i:02}"),
            source: LibrarySource::UserStartMenu,
        })
        .collect()
}

/// 在 draw_stable 的原始画面（窗口坐标）里数一块区域的近似色像素。
/// premultiplied 通道在不透明处（alpha 255）与本色相等，只数不透明的像素，
/// 滑块底（窗口白底、面板实底）都是不透明的
fn count_in_shot(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    rgb: [u8; 3],
) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = buffer.as_slice()[(y * buffer.width() + x) as usize];
            if p.alpha == 255
                && p.red.abs_diff(rgb[0]) <= 5
                && p.green.abs_diff(rgb[1]) <= 5
                && p.blue.abs_diff(rgb[2]) <= 5
            {
                n += 1;
            }
        }
    }
    n
}

/// 合成快照（面板坐标）里一块区域的近似色像素数，容差同 [`count_in_shot`]。
fn count_in_png(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    rgb: [u8; 3],
) -> usize {
    count_pixels(buffer, x0, y0, x1, y1, |p| {
        p.r.abs_diff(rgb[0]) <= 5 && p.g.abs_diff(rgb[1]) <= 5 && p.b.abs_diff(rgb[2]) <= 5
    })
}

/// 在添加窗口列表区中心滚一下滚轮。`down` 为真向下滚，超出范围的增量会被夹住
fn scroll_add(window: &slint::platform::software_renderer::MinimalSoftwareWindow, down: bool) {
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(290f32, 300f32),
        delta_x: 0f32,
        delta_y: if down { -10000f32 } else { 10000f32 },
    });
}

/// 在网格区里发一次滚轮事件。位置 (92, 144) 是格间十字间隙，避开条目的悬停态
fn scroll_grid(windows: &super::snapshots::PanelWindows, delta_y: f32) {
    windows.main.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(92f32, 144f32),
        delta_x: 0f32,
        delta_y,
    });
}

/// 网格：内容超出一屏（51 条 8 列 = 7 行）时滑块出现、滚到底落到最底。
/// 检查段按行数现算：滑块高 = 视口高*视口高/内容高，未滚时滑块贴顶端、
/// 滚到底贴底端，两图滑块之外各有一段"只属于另一张图"的检查带
#[test]
fn 网格内容超出一屏时滑块出现滚到底落到最底() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    select_tab(&app, 1, &[]);

    let rows = super::dispatch(|st| st.rows_model.row_count()).expect("状态应当已初始化") as f32;
    let content_h = 2.0 * GRID_PAD + rows * grid_row_step();
    let vp = GRID_VIEWPORT_H;
    let thumb_h = vp * vp / content_h;
    assert!(
        content_h > vp && vp - thumb_h >= 32.0,
        "搭建前提：多行分页（{rows} 行、内容高 {content_h}）的滑块高 {thumb_h} 应当留出两个只属于一张图的检查段"
    );
    let (list_top, list_bottom) = (TAB_BAR_H, PANEL_HEIGHT as f32);
    // 只属于顶图的段（y 用 u32 截断，截掉的半像素都在滑块内部，不影响判定）
    let top_seg = (
        (list_top + 8.0) as u32,
        (list_top + (vp - thumb_h) - 8.0) as u32,
    );
    // 只属于底图的段
    let bottom_seg = (
        (list_bottom - (vp - thumb_h) + 8.0) as u32,
        (list_bottom - 8.0) as u32,
    );

    // 未滚：滑块贴着可视区顶端，顶部段有滑块色、底部段没有
    let top = snapshot(
        &windows.main,
        "36-grid-scrollbar-top",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let band = GRID_BAND;
    let at_top = count_in_png(&top, band.0, top_seg.0, band.1, top_seg.1, GRID_THUMB);
    assert!(
        at_top >= 100,
        "内容超出一屏时网格右缘（x {}..{}）应当出现常显滑块，顶部段实际只有 {at_top} 个滑块色像素",
        band.0,
        band.1
    );
    let at_bottom = count_in_png(&top, band.0, bottom_seg.0, band.1, bottom_seg.1, GRID_THUMB);
    assert_eq!(
        at_bottom, 0,
        "未滚动时滑块应当贴着顶端，底部段不该有滑块色像素"
    );
    // 轨道贯通整个视口：滑块不在的段里也要有轨道色
    let track = GRID_TRACK_BAND;
    let track_below = count_in_png(
        &top,
        track.0,
        bottom_seg.0,
        track.1,
        bottom_seg.1,
        GRID_TRACK,
    );
    assert!(
        track_below >= 100,
        "未滚动时滑块下方的轨道应当贯通到底部段，实际只有 {track_below} 个轨道色像素"
    );

    // 滚到底：滑块落到最底，顶部段清空、底部段出现
    scroll_grid(&windows, -10000.0);
    let bottom = snapshot(
        &windows.main,
        "37-grid-scrollbar-bottom",
        true,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    let top_now = count_in_png(&bottom, band.0, top_seg.0, band.1, top_seg.1, GRID_THUMB);
    assert_eq!(
        top_now, 0,
        "滚到底之后滑块应当离开顶部段，实际顶部段还有 {top_now} 个滑块色像素"
    );
    let bottom_now = count_in_png(
        &bottom,
        band.0,
        bottom_seg.0,
        band.1,
        bottom_seg.1,
        GRID_THUMB,
    );
    assert!(
        bottom_now >= 100,
        "滚到底之后滑块应当落到列表最底部，底部段实际只有 {bottom_now} 个滑块色像素"
    );
    let track_above = count_in_png(&bottom, track.0, top_seg.0, track.1, top_seg.1, GRID_TRACK);
    assert!(
        track_above >= 100,
        "滚到底之后滑块上方的轨道应当贯通到顶部段，实际只有 {track_above} 个轨道色像素"
    );
    // 轨道从列表最顶端就有：只给尺寸不写 y 的元素会被摆到正中，滚到底时顶端这一段就空了
    let track_from_top = count_in_png(
        &bottom,
        track.0,
        list_top as u32,
        track.1,
        list_top as u32 + 8,
        GRID_TRACK,
    );
    assert!(
        track_from_top >= 10,
        "滚到底之后轨道应当从列表顶端贯通下来，顶端 8 行实际只有 {track_from_top} 个轨道色像素"
    );
}

/// 网格：内容不足一屏（默认系统工具分页，2 行）时滚动条整根不画。
/// 这条也锁住"不足一屏不出现"不随实现漂移：visible 条件被去掉时整条滑块会画满
#[test]
fn 网格内容不足一屏时滚动条整根不出现() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, windows, _) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    // 不切分页：系统工具分页行数少，内容高不超过可视区
    let rows = super::dispatch(|st| st.rows_model.row_count()).expect("状态应当已初始化");
    assert!(
        2.0 * GRID_PAD + rows as f32 * grid_row_step() <= GRID_VIEWPORT_H,
        "搭建前提：默认分页的行数（{rows}）不应超过可视区"
    );

    let shot = draw_stable(&windows.main, "网格不足一屏", PANEL_WIDTH, PANEL_HEIGHT);
    let band = GRID_BAND;
    let any = count_in_shot(
        &shot,
        band.0,
        TAB_BAR_H as u32,
        band.1,
        PANEL_HEIGHT,
        GRID_THUMB,
    );
    assert_eq!(
        any, 0,
        "内容不足一屏时网格右缘不该有滑块色像素，实际有 {any} 个"
    );
    let track = GRID_TRACK_BAND;
    // 上界不含最底一行：那是面板底边的抗锯齿像素 (225,225,227)，恰好落进轨道色的容差
    let any_track = count_in_shot(
        &shot,
        track.0,
        TAB_BAR_H as u32,
        track.1,
        PANEL_HEIGHT - 1,
        GRID_TRACK,
    );
    assert_eq!(
        any_track, 0,
        "内容不足一屏时网格右缘也不该有轨道色像素，实际有 {any_track} 个"
    );
}

/// 添加窗口：60 条加布局条目后列表多行，滑块出现、滚到底落到最底。
/// 检查段按实际行数现算（同网格测试的算法），列表可视区 y 176..432：
/// 标题条 52 + 上内边距 24 + 搜索框 44 + 间距 12 + 筛选行 32 + 间距 12 = 176 起，
/// 底部两行 36 与两处 12 间距、下内边距 24 → 432 止
#[test]
fn 添加窗口内容超出一屏时滑块出现滚到底落到最底() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Light,
        ..Settings::default()
    };
    let (_app, windows, _) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &settings,
        &many_apps(),
    );
    super::dispatch(|st| st.open_add_window());
    // 全部条目统一纯蓝图标：滚动条带在条目右缘之外，但统一配色让任何溢出都可分辨
    fill_icons_with(&[], |_, size, _| Some(solid_icon(size, [0x2b, 0x6c, 0xb0])));
    show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);
    let rows =
        super::dispatch(|st| st.add_rows_model.row_count()).expect("状态应当已初始化") as f32;
    let vp = 256.0f32;
    let content_h = 2.0 + rows * 48.0;
    let thumb_h = vp * vp / content_h;
    assert!(
        content_h > vp && vp - thumb_h >= 32.0,
        "搭建前提：{rows} 行的列表（内容高 {content_h}）的滑块高 {thumb_h} 应当留出两个只属于一张图的检查段"
    );
    let (list_top, list_bottom) = (176.0f32, 432.0f32);
    let top_seg = (
        (list_top + 8.0) as u32,
        (list_top + (vp - thumb_h) - 8.0) as u32,
    );
    let bottom_seg = (
        (list_bottom - (vp - thumb_h) + 8.0) as u32,
        (list_bottom - 8.0) as u32,
    );

    // 未滚：滑块贴着列表顶端
    let top = snapshot(
        &windows.add,
        "34-add-scrollbar-top",
        true,
        ADD_WIDTH,
        ADD_HEIGHT,
    );
    let band = ADD_BAND;
    let at_top = count_in_png(&top, band.0, top_seg.0, band.1, top_seg.1, ADD_THUMB);
    assert!(
        at_top >= 100,
        "内容超出一屏时添加窗口列表右缘（x {}..{}）应当出现常显滑块，顶部段实际只有 {at_top} 个滑块色像素",
        band.0,
        band.1
    );
    let at_bottom = count_in_png(&top, band.0, bottom_seg.0, band.1, bottom_seg.1, ADD_THUMB);
    assert_eq!(
        at_bottom, 0,
        "未滚动时滑块应当贴着顶端，底部段不该有滑块色像素"
    );

    // 滚到底：滑块落到列表最底
    scroll_add(&windows.add, true);
    let bottom = snapshot(
        &windows.add,
        "35-add-scrollbar-bottom",
        true,
        ADD_WIDTH,
        ADD_HEIGHT,
    );
    let top_now = count_in_png(&bottom, band.0, top_seg.0, band.1, top_seg.1, ADD_THUMB);
    assert_eq!(
        top_now, 0,
        "滚到底之后滑块应当离开顶部段，实际顶部段还有 {top_now} 个滑块色像素"
    );
    let bottom_now = count_in_png(
        &bottom,
        band.0,
        bottom_seg.0,
        band.1,
        bottom_seg.1,
        ADD_THUMB,
    );
    assert!(
        bottom_now >= 100,
        "滚到底之后滑块应当落到列表最底部，底部段实际只有 {bottom_now} 个滑块色像素"
    );
    // 轨道贯通整个视口：滑块不在的段里也要有轨道色
    let track = ADD_TRACK_BAND;
    let track_above = count_in_png(&bottom, track.0, top_seg.0, track.1, top_seg.1, ADD_TRACK);
    assert!(
        track_above >= 100,
        "滚到底之后滑块上方的轨道应当贯通到顶部段，实际只有 {track_above} 个轨道色像素"
    );
    // 轨道从列表最顶端就有：只给尺寸不写 y 的元素会被摆到正中，滚到底时顶端这一段就空了
    let track_from_top = count_in_png(
        &bottom,
        track.0,
        list_top as u32,
        track.1,
        list_top as u32 + 8,
        ADD_TRACK,
    );
    assert!(
        track_from_top >= 10,
        "滚到底之后轨道应当从列表顶端贯通下来，顶端 8 行实际只有 {track_from_top} 个轨道色像素"
    );
    let track_below = count_in_png(
        &top,
        track.0,
        bottom_seg.0,
        track.1,
        bottom_seg.1,
        ADD_TRACK,
    );
    assert!(
        track_below >= 100,
        "未滚动时滑块下方的轨道应当贯通到底部段，实际只有 {track_below} 个轨道色像素"
    );
}

/// 添加窗口：内容不足一屏（搜「应用 59」只有 1 行）时滚动条整根不画
#[test]
fn 添加窗口内容不足一屏时滚动条整根不出现() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Light,
        ..Settings::default()
    };
    let (_app, windows, _) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &settings,
        &many_apps(),
    );
    super::dispatch(|st| {
        st.open_add_window();
        st.add_query_changed("应用 59".into());
    });
    let rows = super::dispatch(|st| st.add_rows_model.row_count()).expect("状态应当已初始化");
    assert_eq!(rows, 1, "搜「应用 59」应当只命中 1 条，1 行");
    fill_icons_with(&[], |_, size, _| Some(solid_icon(size, [0x2b, 0x6c, 0xb0])));
    show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);

    let shot = draw_stable(&windows.add, "添加窗口不足一屏", ADD_WIDTH, ADD_HEIGHT);
    let band = ADD_BAND;
    // 列表可视区 y 176..432（标题条 52 + 内边距与搜索、筛选各行推得；滑块应当整根不在）
    let any = count_in_shot(&shot, band.0, 176, band.1, 432, ADD_THUMB);
    assert_eq!(
        any, 0,
        "内容不足一屏时添加窗口列表右缘不该有滑块色像素，实际有 {any} 个"
    );
    let track = ADD_TRACK_BAND;
    let any_track = count_in_shot(&shot, track.0, 176, track.1, 432, ADD_TRACK);
    assert_eq!(
        any_track, 0,
        "内容不足一屏时添加窗口列表右缘也不该有轨道色像素，实际有 {any_track} 个"
    );
}
