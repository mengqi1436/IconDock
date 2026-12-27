//! 面板网格的滚动行为回归测试。
//!
//! 根因：Slint 1.19 的 `Flickable` 没显式写 `content-height` 时，自动算法只合并
//! 布局类型的子元素；网格视口是手算坐标的 `Rectangle`，不算布局子元素，内容高度
//! 恒等于 Flickable 自身高度，运行时放行滚轮的条件 `content_height > height` 恒
//! 不成立，滚轮与拖动都被丢弃。修法是给 Flickable 显式声明 `content-height`。
//! 这里锁的都是用户能观察到的行为：滚得下去、回得上来、不该滚的时候不动、
//! 滚出去的内容不越界画到标签栏上。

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

/// 每行的高：图标 64（样例档）+ 名称区 + 行距。
fn row_height() -> f32 {
    64.0 + CELL_NAME_AREA + GRID_SP
}

/// 网格可视区的高：面板 520 减去顶部标签栏 52。
const VIEWPORT_H: f32 = PANEL_HEIGHT as f32 - TAB_BAR_H;

/// 最后一行第一格的图标底色：纯红，滚到底后按颜色认出"这就是最后一行的条目"。
/// 这一格的条目路径不存在、按失效样式淡化，但淡化不改色相：红通道显著高出
/// 绿蓝两通道、绿蓝彼此接近就是它（其余图标是绿/蓝/紫/黄褐轮换，面板底与
/// 角标橙都不满足绿蓝接近）。
const LAST_ROW_COLOR: [u8; 3] = [255, 26, 26];

fn is_last_row_red(p: Rgb8Pixel) -> bool {
    p.r > 200 && p.r > p.g + 40 && p.r > p.b + 40 && p.g.abs_diff(p.b) <= 30
}

/// 实心色块图标（快照环境不渲染文字，条目靠图标色块识别）。
fn solid_icon(size: u32, rgb: [u8; 3]) -> RgbaIcon {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..size * size {
        pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    RgbaIcon::new(size, size, pixels)
}

/// 按待填清单序号轮换的实心色块，让不同条目可分辨。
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

/// 两张原始渲染画面不同像素的个数。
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

/// 原始渲染画面（不带快照输出加的边距）里 (x,y) 处的像素。
fn raw_pixel(
    buffer: &SharedPixelBuffer<PremultipliedRgbaColor>,
    x: u32,
    y: u32,
) -> PremultipliedRgbaColor {
    buffer.as_slice()[(y * buffer.width() + x) as usize]
}

/// 预乘色按四通道比较（`PremultipliedRgbaColor` 没有派生相等比较）。
fn raw_eq(a: PremultipliedRgbaColor, b: PremultipliedRgbaColor) -> bool {
    a.alpha == b.alpha && a.red == b.red && a.green == b.green && a.blue == b.blue
}

/// 搭一个"常用"分页条目多到要滚动的面板（顶部标签栏、64 像素档），切过去并填图标：
/// 最后一行第一格给纯红图标，其余按序号轮换色。返回临时目录（保活）与面板。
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
    // 条目 51 个的多行分页在第二个标签（"常用"）里，不切过去只有默认分页的 9 格 2 行，
    // 本来就不需要滚
    select_tab(&app, 1, &[]);

    let rows = super::dispatch(|st| st.rows_model.row_count()).expect("状态应当已初始化");
    assert!(
        2.0 * GRID_PAD + rows as f32 * row_height() > VIEWPORT_H + row_height(),
        "搭建前提：行数必须多到滚到底后第一行完全出可视区（实际 {rows} 行）"
    );

    // 找出最后一行第一格的条目标识，给它纯红图标（比按序号取色稳）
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

/// 在网格区里发一次滚轮事件；负的 delta 向下滚（看后面的内容），正的滚回。
/// 快照平台下这个事件直接移动内容，不经动画。
/// 位置 (92, 144) 是第一、二列与第一、二行之间的格间十字间隙：滚轮事件的坐标
/// 会点亮落点那一格的悬停态，选间隙避开条目格，逐像素比较才不会被悬停底污染。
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

    // 顶部基准：落盘一张供人工检查，另画一遍留作逐像素比较的基准
    let _top_shot = snapshot_output(&windows, "32-grid-scroll-top");
    let top = draw_stable(&windows.main, "顶部基准", PANEL_WIDTH, PANEL_HEIGHT);

    // 一滚到底：画面必须发生实质变化
    scroll(&windows, -10000.0);
    let bottom = draw_stable(&windows.main, "滚到底", PANEL_WIDTH, PANEL_HEIGHT);
    let changed = diff_pixels(&top, &bottom);
    assert!(
        changed > 1000,
        "向下滚后画面应当发生实质变化，实际只差 {changed} 个像素"
    );

    // 滚到底后落盘一张：最后一行第一格的图标中心必须是纯红。滚到底时最后一行
    // 图标中心恰好落在可视区往下 (32 + 可视区高 - 内边距 - 行高) 处，与行数无关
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

    // 往回滚到顶：画面与最初逐像素一致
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
    // 不切分页：默认的系统工具分页只有 9 格 2 行，内容高 244，不超过可视区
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
    // 反方向同理（本来就在顶部，更不该动）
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

    // 第一行图标中心（面板 (52, 104)）滚前是色块；滚到底后这里必须换成了别的内容
    // （第一行已经滚出可视区顶边）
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

    // 标签栏区域滚动前后逐像素一致：滚出去的内容不许越界画到标签栏上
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

/// 快照出图的简写（浅色 Mica、面板默认尺寸）。
fn snapshot_output(windows: &PanelWindows, name: &str) -> SharedPixelBuffer<Rgb8Pixel> {
    super::snapshots::snapshot(&windows.main, name, true, PANEL_WIDTH, PANEL_HEIGHT)
}
