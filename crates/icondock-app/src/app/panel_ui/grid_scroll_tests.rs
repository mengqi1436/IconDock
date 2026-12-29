//! 面板网格滚动回归测试：滚得下去、回得上来、不足一屏不动、滚出去不画到标签栏上。
//! 手算坐标的 `Rectangle` 视口不会被 Flickable 自动算进 `content-height`，必须显式写。

use icondock_core::model::{Settings, TabBarPos, Theme};
use icondock_core::platform::RgbaIcon;
use slint::platform::software_renderer::PremultipliedRgbaColor;
use slint::{Model, Rgb8Pixel, SharedPixelBuffer};

use super::grid::{CELL_NAME_AREA, GRID_PAD, GRID_SP, TAB_BAR_H};
use super::snapshots::{
    build_panel, draw_stable, fill_icons_with, install_platform, pixel_at, sample_layout_many,
    sample_scan, select_tab, show_window, PanelWindows, PANEL_HEIGHT, PANEL_WIDTH,
};
use crate::App;

fn row_height() -> f32 {
    64.0 + CELL_NAME_AREA + GRID_SP
}

const VIEWPORT_H: f32 = PANEL_HEIGHT as f32 - TAB_BAR_H;

/// 最后一行第一格给纯红图标，滚到底后按颜色认它。条目路径失效会被淡化，
/// 但淡化不改色相：红通道远高于绿蓝、绿蓝接近即可认出，不会跟橙角标混淆。
const LAST_ROW_COLOR: [u8; 3] = [255, 26, 26];

fn is_last_row_red(p: Rgb8Pixel) -> bool {
    p.r > 200 && p.r > p.g + 40 && p.r > p.b + 40 && p.g.abs_diff(p.b) <= 30
}

/// 快照环境不渲染文字，条目只能靠图标色块区分
fn solid_icon(size: u32, rgb: [u8; 3]) -> RgbaIcon {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..size * size {
        pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    RgbaIcon::new(size, size, pixels)
}

fn seq_icon(size: u32, i: usize) -> RgbaIcon {
    const COLORS: [[u8; 3]; 6] = [
        [0x2d, 0x7d, 0x46],
        [0x2b, 0x6c, 0xb0],
        [0xb0, 0x4a, 0x2b],
        [0x6a, 0x3d, 0x9a],
        [0x9a, 0x7a, 0x1f],
        [0x1f, 0x8a, 0x8a],
    ];
    solid_icon(size, COLORS[i % COLORS.len()])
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

/// 取窗口原始画面（未加快照边距）里的像素
fn raw_pixel(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x: u32,
    y: u32,
) -> PremultipliedRgbaColor {
    buffer.as_slice()[(y * buffer.width() + x) as usize]
}

fn raw_eq(a: PremultipliedRgbaColor, b: PremultipliedRgbaColor) -> bool {
    a.alpha == b.alpha && a.red == b.red && a.green == b.green && a.blue == b.blue
}

/// 搭一个「常用」分页多到要滚动的面板并填好图标；返回临时目录只为保活
fn build_scrolling_tab() -> (tempfile::TempDir, App, PanelWindows) {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let settings = Settings {
        theme: Theme::Light,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &settings,
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    // 默认分页只有 9 格 2 行不用滚，多行分页在第 2 个标签「常用」
    select_tab(&app, 1, &[]);

    let rows = super::dispatch(|st| st.rows_model.row_count()).expect("状态应当已初始化");
    assert!(
        2.0 * GRID_PAD + rows as f32 * row_height() > VIEWPORT_H + row_height(),
        "搭建前提：行数必须多到滚到底后第一行完全出可视区（实际 {rows} 行）"
    );

    let last_identity = super::dispatch(|st| {
        st.identity_cells.iter().find_map(|(identity, cells)| {
            (cells.first() == Some(&(rows - 1, 0))).then(|| identity.clone())
        })
    })
    .expect("状态应当已初始化")
    .expect("最后一行第一格的条目应当已登记格子位置");
    fill_icons_with(&[], |identity, size, i| {
        if identity == last_identity {
            Some(solid_icon(size, LAST_ROW_COLOR))
        } else {
            Some(seq_icon(size, i))
        }
    });
    (dir, app, windows)
}

/// 在网格区发滚轮事件，负 delta 向下滚。快照下不经动画直接移动内容。
/// 坐标选在格间十字间隙：滚轮落点会点亮格子悬停底，落在格子上会污染逐像素对比。
fn scroll(windows: &PanelWindows, delta_y: f32) {
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(92f32, 144f32),
            delta_x: 0f32,
            delta_y,
        });
}

#[test]
fn 多行分页滚轮能滚到底也滚得回顶() {
    let (_dir, _app, windows) = build_scrolling_tab();

    let _top_shot = snapshot_output(&windows, "32-grid-scroll-top");
    let top = draw_stable(&windows.main, "顶部基准", PANEL_WIDTH, PANEL_HEIGHT);

    scroll(&windows, -10000.0);
    let bottom = draw_stable(&windows.main, "滚到底", PANEL_WIDTH, PANEL_HEIGHT);
    let changed = diff_pixels(&top, &bottom);
    assert!(
        changed > 1000,
        "向下滚后画面应当发生实质变化，实际只差 {changed} 个像素"
    );

    // 滚到底后最后一行图标中心的 y 与总行数无关，只由可视区底边往上推
    let bottom_shot = snapshot_output(&windows, "33-grid-scroll-bottom");
    let center_y = (TAB_BAR_H + 32.0 + VIEWPORT_H - GRID_PAD - row_height()) as u32;
    let center = pixel_at(&bottom_shot, GRID_PAD as u32 + 32, center_y);
    assert!(
        is_last_row_red(center),
        "滚到底后 ({},{}) 应当是最后一行的条目（红色图标，失效淡化后仍偏红），实际 ({},{},{})",
        GRID_PAD as u32 + 32,
        center_y,
        center.r,
        center.g,
        center.b
    );

    scroll(&windows, 10000.0);
    let back = draw_stable(&windows.main, "滚回顶部", PANEL_WIDTH, PANEL_HEIGHT);
    assert_eq!(
        diff_pixels(&top, &back),
        0,
        "滚回顶部后画面应当与最初逐像素一致"
    );
}

#[test]
fn 内容不超过可视区时滚轮不动画面() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (_app, windows, _platform) = build_panel(
        dir.path(),
        &sample_layout_many(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    let rows = super::dispatch(|st| st.rows_model.row_count()).expect("状态应当已初始化");
    assert!(
        2.0 * GRID_PAD + rows as f32 * row_height() <= VIEWPORT_H,
        "搭建前提：默认分页的行数不应超过可视区（实际 {rows} 行）"
    );

    let before = draw_stable(&windows.main, "滚前", PANEL_WIDTH, PANEL_HEIGHT);
    scroll(&windows, -10000.0);
    let after = draw_stable(&windows.main, "向下滚", PANEL_WIDTH, PANEL_HEIGHT);
    assert_eq!(
        diff_pixels(&before, &after),
        0,
        "内容不超过可视区时，滚轮不该改变画面"
    );
    scroll(&windows, 10000.0);
    let after_back = draw_stable(&windows.main, "向上滚", PANEL_WIDTH, PANEL_HEIGHT);
    assert_eq!(
        diff_pixels(&before, &after_back),
        0,
        "内容不超过可视区时，滚轮不该改变画面"
    );
}

#[test]
fn 滚到底后第一行滚出可视区不越界画到标签栏上() {
    let (_dir, _app, windows) = build_scrolling_tab();

    let top = draw_stable(&windows.main, "顶部", PANEL_WIDTH, PANEL_HEIGHT);
    scroll(&windows, -10000.0);
    let bottom = draw_stable(&windows.main, "滚到底", PANEL_WIDTH, PANEL_HEIGHT);

    let first_x = GRID_PAD as u32 + 32;
    let first_y = TAB_BAR_H as u32 + GRID_PAD as u32 + 32;
    let before = raw_pixel(&top, first_x, first_y);
    let saturation = before.red.max(before.green).max(before.blue)
        - before.red.min(before.green).min(before.blue);
    assert!(
        saturation > 40,
        "搭建前提：滚前第一行第一个图标格中心应当是图标色块"
    );
    let after = raw_pixel(&bottom, first_x, first_y);
    assert!(
        !raw_eq(before, after),
        "滚到底后第一行应当已滚出可视区顶边（图标中心处应当换成别的内容）"
    );

    for y in 0..TAB_BAR_H as u32 {
        for x in 0..PANEL_WIDTH {
            let a = raw_pixel(&top, x, y);
            let b = raw_pixel(&bottom, x, y);
            assert!(
                raw_eq(a, b),
                "滚动后标签栏 ({x},{y}) 的像素变了：网格内容越界画进了标签栏"
            );
        }
    }
}

fn snapshot_output(windows: &PanelWindows, name: &str) -> SharedPixelBuffer<Rgb8Pixel> {
    super::snapshots::panel_shot(&windows.main, name, true)
}
