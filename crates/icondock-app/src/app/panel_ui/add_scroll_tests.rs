//! 添加窗口的滚动行为回归测试。
//!
//! Flickable 不写 `content-height` 时按自身高度自动算（自动算法只合并布局类型的
//! 子元素，这里的视口是手算坐标的 Rectangle，不算数），运行时放行滚轮的条件
//! `content_height > 视口高` 恒不成立：列表再多也只能看见前 5 行，滚轮与拖动都没反应。
//! 这里的用例只断言用户观察得到的画面变化，不碰实现细节。

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor};
use slint::platform::WindowEvent;
use slint::{LogicalPosition, Model, Rgb8Pixel, SharedPixelBuffer};

use super::snapshots::{
    build_panel, count_pixels, draw_stable, fill_icons_with, install_platform, sample_layout_many,
    show_window, snapshot, ADD_HEIGHT, ADD_WIDTH,
};
use icondock_core::model::{Display, Settings, TabBarPos, Target, Theme};
use icondock_core::platform::{LibrarySource, RgbaIcon, ScannedTarget};

/// 最后一条「应用 59」的独占图标色：滚到底后它在可视区出现，是"看到了最后一条"的记号
const LAST_COLOR: [u8; 3] = [0xc8, 0x2b, 0x2b];
/// 其余条目的统一图标色
const REST_COLOR: [u8; 3] = [0x2b, 0x6c, 0xb0];

/// 60 条「应用 NN」：60 条 = 20 行，列表可视区只放得下 5 行，必须滚动才看得到全部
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

/// 纯色方块图标
fn solid_icon(size: u32, rgb: [u8; 3]) -> RgbaIcon {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..size * size {
        pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    RgbaIcon::new(size, size, pixels)
}

/// 最后一条「应用 59」给纯红，其余统一纯蓝：靠颜色认条目，不靠清单序号
fn fill_two_colors() {
    fill_icons_with(&[], |identity, size, _| {
        Some(if identity.ends_with("/59") {
            solid_icon(size, LAST_COLOR)
        } else {
            solid_icon(size, REST_COLOR)
        })
    });
}

/// 合成后的快照里列表可视区（面板坐标 x 24..556、y 176..420）的红色图标像素数
fn last_row_red(buffer: &SharedPixelBuffer<Rgb8Pixel>) -> usize {
    count_pixels(buffer, 24, 176, 556, 420, |p| {
        p.r.abs_diff(LAST_COLOR[0]) <= 6
            && p.g.abs_diff(LAST_COLOR[1]) <= 6
            && p.b.abs_diff(LAST_COLOR[2]) <= 6
    })
}

/// 在 draw_stable 的原始画面（窗口坐标）里数一块区域的近似色像素。
/// premultiplied 通道在不透明处（alpha 255）与本色相等，这里只数不透明的像素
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
                && p.red.abs_diff(rgb[0]) <= 6
                && p.green.abs_diff(rgb[1]) <= 6
                && p.blue.abs_diff(rgb[2]) <= 6
            {
                n += 1;
            }
        }
    }
    n
}

/// 两张原始画面的列表可视区（窗口 y 176..420）是否逐字节相同。
/// `PremultipliedRgbaColor` 没实现 `PartialEq`，比字节。搜索框里有聚焦的文本光标，
/// 它的闪烁走真实时钟、不随快照平台的假时钟走，比较必须避开搜索框那一带；
/// 滚动是否复位、滚动条回没回到顶部，都落在这段列表区里
fn list_region_identical(
    a: &SharedPixelBuffer<PremultipliedRgbaColor>,
    b: &SharedPixelBuffer<PremultipliedRgbaColor>,
) -> bool {
    const LIST_TOP: usize = 176;
    const LIST_BOTTOM: usize = 420;
    let start = LIST_TOP * a.width() as usize * 4;
    let end = LIST_BOTTOM * a.width() as usize * 4;
    a.as_bytes()[start..end] == b.as_bytes()[start..end]
}

/// 在添加窗口列表区中心滚一下滚轮。`down` 为真向下滚，超出范围的增量会被夹住
fn scroll(window: &MinimalSoftwareWindow, down: bool) {
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(290f32, 300f32),
        delta_x: 0f32,
        delta_y: if down { -10000f32 } else { 10000f32 },
    });
}

/// 把指针挪到标题条的空白处（无 hover 视觉效果），清掉滚轮事件落在条目上留下的悬停态。
/// 比较滚动前后的画面时，悬停高亮是无关的干扰
fn clear_hover(window: &MinimalSoftwareWindow) {
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(10f32, 10f32),
    });
}

/// 没有搜索词（60 条 20 行）：向下滚画面发生实质变化、最后一条出现在可视区；
/// 往回滚到顶后画面与最初逐像素一致
#[test]
fn 没有搜索词时列表滚到底再滚回顶画面复原() {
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
    fill_two_colors();
    show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);

    let baseline = draw_stable(&windows.add, "滚回基准", ADD_WIDTH, ADD_HEIGHT);
    let top = snapshot(
        &windows.add,
        "30-add-scroll-top",
        true,
        ADD_WIDTH,
        ADD_HEIGHT,
    );
    // 最后一条在第 20 行，初始可视区（前 5 行）里不该有它
    assert_eq!(
        last_row_red(&top),
        0,
        "初始画面只该看到前 5 行，不该出现最后一条的红色图标"
    );

    scroll(&windows.add, true);
    let bottom = snapshot(
        &windows.add,
        "31-add-scroll-bottom",
        true,
        ADD_WIDTH,
        ADD_HEIGHT,
    );
    let moved = top
        .as_slice()
        .iter()
        .zip(bottom.as_slice())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        moved > 500,
        "向下滚之后画面应当发生实质变化，实际只有 {moved} 个像素不同"
    );
    let red = last_row_red(&bottom);
    assert!(
        red >= 100,
        "滚到底之后最后一行的图标色块应当出现在可视区，实际 {red} 个红色像素"
    );

    scroll(&windows.add, false);
    clear_hover(&windows.add);
    let returned = draw_stable(&windows.add, "滚回顶", ADD_WIDTH, ADD_HEIGHT);
    assert!(
        list_region_identical(&returned, &baseline),
        "滚回顶之后列表区的画面应当与最初逐像素一致"
    );
}

/// 搜索「应用」命中全部 60 条（20 行）：滚到底能看到第 60 条。
/// 这是用户报告的"应用添加时无法搜索到全部"的直接对应——命中都在行模型里，
/// 只是滚不动看不见
#[test]
fn 搜索命中全部时滚动能看到最后一条() {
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
        st.add_query_changed("应用".into());
    });
    // 数据层前提：60 条全命中 = 20 行。搜到而看不见，问题只在滚动
    let rows = super::dispatch(|st| st.add_rows_model.row_count());
    assert_eq!(rows, Some(20), "搜「应用」应当命中全部 60 条，共 20 行");
    fill_two_colors();
    show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);

    // 滚之前第 60 条不在可视区
    let before = draw_stable(&windows.add, "搜索滚前", ADD_WIDTH, ADD_HEIGHT);
    assert_eq!(
        count_in_shot(&before, 24, 176, 556, 420, LAST_COLOR),
        0,
        "滚动之前不该看到最后一条的红色图标"
    );

    scroll(&windows.add, true);
    let after = draw_stable(&windows.add, "搜索滚到底", ADD_WIDTH, ADD_HEIGHT);
    let red = count_in_shot(&after, 24, 176, 556, 420, LAST_COLOR);
    assert!(
        red >= 100,
        "搜索命中全部时滚到底应当看到第 60 条（应用 59）的图标，实际 {red} 个红色像素"
    );
}

/// 命中不超过一屏（搜「应用 59」只有 1 条）：滚轮不改变画面。不该滚的时候不动
#[test]
fn 命中不足一屏时滚轮不动画面() {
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
    let rows = super::dispatch(|st| st.add_rows_model.row_count());
    assert_eq!(rows, Some(1), "搜「应用 59」应当只命中 1 条，1 行");
    fill_two_colors();
    show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);

    let before = draw_stable(&windows.add, "不足一屏滚前", ADD_WIDTH, ADD_HEIGHT);
    scroll(&windows.add, true);
    clear_hover(&windows.add);
    let after = draw_stable(&windows.add, "不足一屏滚后", ADD_WIDTH, ADD_HEIGHT);
    assert!(
        list_region_identical(&before, &after),
        "内容不足一屏时滚轮不该改变列表区的画面"
    );
}
