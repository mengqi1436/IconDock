//! 说明文档用截图（`docs/screenshots/`），在内存里出图、不弹窗。
//! 与快照测试的三点区别：
//! 1. 软件渲染不做矢量边缘抗锯齿，所以按 4 倍画再四合一缩到 2 倍消除圆角锯齿；
//! 2. 保留透明通道，贴到网页任何底色上都行；
//! 3. 用演示条目和现画的示意图标，不依赖本机真实软件图标。
//!
//! 默认 `#[ignore]` 防止测试误写仓库文件。改界面后手动重新生成：
//! `cargo test -p icondock-app --locked -- --ignored --nocapture doc_shots`

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor};
use slint::SharedPixelBuffer;
use slint::{Model, PhysicalSize};

use icondock_core::layout_ops;
use icondock_core::model::{
    Display, IdGenerator, Layout, Panel, Settings, SystemTool, TabBarPos, Target, Theme,
};
use icondock_core::platform::{LibrarySource, RgbaIcon, ScannedTarget};

use super::actions::system_entry_id;
use super::grid::{GRID_PAD, TAB_BAR_H};
use super::snapshots::{
    build_panel, draw_stable, fill_icons_with, install_platform, write_png, PanelWindows,
    ADD_HEIGHT, ADD_WIDTH, PANEL_HEIGHT, PANEL_WIDTH, PROPS_HEIGHT, PROPS_WIDTH,
};
use crate::App;

/// 渲染倍数（成品图缩半，即 2 倍图）
const RENDER: u32 = 4;

/// 示意图标轮廓线宽，以图标边长为 1
const STROKE: f32 = 0.045;

thread_local! {
    /// 按条目标识缓存画好的示意图标，网格/搜索/添加窗口复用同一份
    static PAINTED: RefCell<HashMap<String, RgbaIcon>> = RefCell::new(HashMap::new());
}

#[test]
#[ignore = "只在重新生成说明文档的截图时手动跑：它往 docs/screenshots 写文件"]
fn 生成文档截图() {
    install_platform();
    let out = out_dir();

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        show(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        fill(&demo, 64);
        shot(
            &windows.main,
            &out,
            "panel-system-tools",
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );

        app.invoke_entry_activated(system_entry_id(SystemTool::Shutdown).into());
        shot(
            &windows.main,
            &out,
            "confirm-shutdown",
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        show(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_tab_selected(1);
        fill(&demo, 64);
        shot(
            &windows.main,
            &out,
            "panel-user-tab",
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );

        app.set_search_query("jsq".into());
        app.invoke_search_query_changed("jsq".into());
        fill(&demo, 64);
        let hits = app.get_search_hits().row_count();
        assert!(hits >= 3, "搜索 jsq 应当命中三条以上，实际 {hits} 条");
        shot(&windows.main, &out, "search", PANEL_WIDTH, PANEL_HEIGHT);
    }
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        show(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_tab_selected(1);
        fill(&demo, 64);
        let pos = slint::LogicalPosition::new(GRID_PAD + 32.0, TAB_BAR_H + GRID_PAD + 32.0);
        let button = slint::platform::PointerEventButton::Right;
        windows
            .main
            .dispatch_event(slint::platform::WindowEvent::PointerPressed {
                position: pos,
                button,
            });
        windows
            .main
            .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: pos,
                button,
            });
        shot(
            &windows.main,
            &out,
            "context-menu",
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Dark);
        show(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_tab_selected(1);
        fill(&demo, 64);
        shot(&windows.main, &out, "dark", PANEL_WIDTH, PANEL_HEIGHT);
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        show(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_tab_selected(1);
        fill(&demo, 64);
        app.invoke_open_settings();
        app.set_settings_theme(0);
        app.set_settings_autostart(true);
        app.set_settings_hide_icons(false);
        shot(&windows.main, &out, "settings", PANEL_WIDTH, PANEL_HEIGHT);
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (_app, windows, demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        super::dispatch(|st| {
            st.open_add_window();
            // 扫描结果回不到这个环境，状态会一直停在"正在扫描"；按扫描完成的稳定态出图
            st.scanning = false;
            st.add_view.selected = [0usize, 4].into_iter().collect();
            st.refresh_add_rows();
        });
        fill(&demo, 64);
        show(&windows.add, ADD_WIDTH, ADD_HEIGHT);
        shot(&windows.add, &out, "add-window", ADD_WIDTH, ADD_HEIGHT);
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (_app, windows, _demo) = panel(dir.path(), TabBarPos::Top, 64, Theme::Light);
        super::dispatch(|st| {
            let props = &st.props;
            props.set_entry_name("邮件".into());
            props.set_type_name("文件".into());
            props.set_name("邮件".into());
            props.set_path(r"C:\Apps\Mail\Mail.exe".into());
            props.set_args("".into());
            props.set_working_dir(r"C:\Apps\Mail".into());
            props.set_path_editable(true);
            props.set_admin_editable(true);
            props.set_run_as_admin(false);
        });
        show(&windows.props, PROPS_WIDTH, PROPS_HEIGHT);
        shot(
            &windows.props,
            &out,
            "props-window",
            PROPS_WIDTH,
            PROPS_HEIGHT,
        );
    }
}

fn panel(
    dir: &Path,
    tab_bar: TabBarPos,
    icon_size: u32,
    theme: Theme,
) -> (App, PanelWindows, Demo) {
    let data = demo(tab_bar, icon_size);
    let settings = Settings {
        theme,
        tab_bar,
        icon_size,
        ..Settings::default()
    };
    let (app, windows, _) = build_panel(dir, &data.layout, &settings, &data.scan);
    (app, windows, data)
}

fn show(window: &MinimalSoftwareWindow, width: u32, height: u32) {
    window.show().expect("在内存窗口上显示不应失败");
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: RENDER as f32,
    });
    // 物理尺寸换算回逻辑尺寸，正好是窗口的默认尺寸（见 snapshots 的 show_window）
    window.set_size(PhysicalSize::new(width * RENDER, height * RENDER));
    draw_stable(window, "文档截图", width * RENDER, height * RENDER);
}

fn shot(window: &MinimalSoftwareWindow, out: &Path, name: &str, width: u32, height: u32) {
    let full = draw_stable(window, name, width * RENDER, height * RENDER);
    let path = out.join(format!("{name}.png"));
    // 这些图要进仓库，压到最高一档并逐行自适应过滤：同样无损，体积不到默认设置的一半
    let (w, h, bytes) = halve(&full);
    write_png(
        &path,
        (w, h, &bytes),
        png::ColorType::Rgba,
        png::Compression::Best,
        png::AdaptiveFilterType::Adaptive,
    );
    eprintln!(
        "[文档截图] {name} {}x{} → {}",
        width * 2,
        height * 2,
        path.display()
    );
}

/// 4 个相邻物理像素平均成 1 个（预乘色直接平均），再除回 alpha 还原成非预乘 RGBA8
fn halve(full: &SharedPixelBuffer<PremultipliedRgbaColor>) -> (u32, u32, Vec<u8>) {
    let (w, h) = (full.width() / 2, full.height() / 2);
    let src = full.as_slice();
    let stride = full.width() as usize;
    let mut bytes = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(dx, dy)| (y as usize * 2 + dy) * stride + x as usize * 2 + dx);
            let avg = |f: fn(&PremultipliedRgbaColor) -> u8| {
                at.iter().map(|&i| u32::from(f(&src[i]))).sum::<u32>() / 4
            };
            let alpha = avg(|p| p.alpha);
            let straight = |v: u32| (v * 255 / alpha.max(1)).min(255) as u8;
            bytes.extend_from_slice(&[
                straight(avg(|p| p.red)),
                straight(avg(|p| p.green)),
                straight(avg(|p| p.blue)),
                alpha as u8,
            ]);
        }
    }
    (w, h, bytes)
}

fn out_dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    std::fs::create_dir_all(&dir).expect("建截图目录不应失败");
    dir
}

// ---- 演示数据 ----

struct Demo {
    layout: Layout,
    scan: Vec<ScannedTarget>,
    icons: HashMap<String, DemoIcon>,
}

#[derive(Clone, Copy)]
enum At {
    File(&'static str),
    Folder(&'static str),
    Url(&'static str),
}

const COMMON: &[(&str, At, Glyph, usize)] = &[
    (
        "邮件",
        At::File(r"C:\Windows\notepad.exe"),
        Glyph::Envelope,
        0,
    ),
    (
        "日历",
        At::File(r"C:\Windows\explorer.exe"),
        Glyph::Calendar,
        3,
    ),
    (
        "照片",
        At::File(r"C:\Windows\System32\charmap.exe"),
        Glyph::Photo,
        4,
    ),
    (
        "音乐",
        At::File(r"C:\Windows\System32\calc.exe"),
        Glyph::Music,
        6,
    ),
    (
        "地图",
        At::File(r"C:\Windows\System32\cmd.exe"),
        Glyph::Compass,
        1,
    ),
    (
        "天气",
        At::File(r"C:\Windows\System32\cleanmgr.exe"),
        Glyph::Sun,
        5,
    ),
    (
        "笔记",
        At::File(r"C:\Windows\System32\magnify.exe"),
        Glyph::Note,
        7,
    ),
    (
        "计算器",
        At::File(r"C:\Windows\System32\osk.exe"),
        Glyph::Calculator,
        2,
    ),
    (
        "终端",
        At::File(r"C:\Windows\System32\winver.exe"),
        Glyph::Terminal,
        8,
    ),
    ("文件", At::Folder(r"C:\Windows"), Glyph::Folder, 0),
    (
        "时钟",
        At::File(r"C:\Windows\System32\msinfo32.exe"),
        Glyph::Clock,
        9,
    ),
    (
        "录音机",
        At::File(r"C:\Windows\System32\narrator.exe"),
        Glyph::Mic,
        3,
    ),
    (
        "云盘",
        At::Url("https://cloud.example.com"),
        Glyph::Cloud,
        5,
    ),
];

const TOOLS: &[(&str, At, Glyph, usize)] = &[
    (
        "设备管理器",
        At::File(r"C:\Windows\System32\devmgmt.msc"),
        Glyph::Sliders,
        9,
    ),
    (
        "磁盘清理",
        At::File(r"C:\Windows\System32\dfrgui.exe"),
        Glyph::Trash,
        8,
    ),
    (
        "事件查看器",
        At::File(r"C:\Windows\System32\eventvwr.msc"),
        Glyph::Chart,
        1,
    ),
    (
        "服务",
        At::File(r"C:\Windows\System32\services.msc"),
        Glyph::Gear,
        2,
    ),
];

const LIBRARY: &[(&str, At, Glyph, usize)] = &[
    (
        "科学计算器",
        At::Url("https://calc.example.com/scientific"),
        Glyph::Calculator,
        9,
    ),
    (
        "程序员计算器",
        At::Url("https://calc.example.com/programmer"),
        Glyph::Calculator,
        5,
    ),
    (
        "天气预报",
        At::Url("https://weather.example.com"),
        Glyph::Sun,
        2,
    ),
    (
        "邮箱",
        At::Url("https://mail.example.com"),
        Glyph::Envelope,
        1,
    ),
    (
        "在线文档",
        At::Folder(r"C:\Windows\System32"),
        Glyph::Folder,
        1,
    ),
    (
        "音乐播放器",
        At::Url("https://music.example.com"),
        Glyph::Music,
        4,
    ),
    (
        "翻译",
        At::Url("https://translate.example.com"),
        Glyph::Note,
        6,
    ),
    (
        "视频会议",
        At::Url("https://meet.example.com"),
        Glyph::Monitor,
        0,
    ),
    ("截图", At::Url("https://snip.example.com"), Glyph::Photo, 3),
];

/// 系统工具分页里非纯动作的五项（真实运行显示系统图标，示意图里画成灰底加线条）
const SYSTEM_TOOLS: &[(SystemTool, Glyph)] = &[
    (SystemTool::ThisPc, Glyph::Monitor),
    (SystemTool::RecycleBin, Glyph::Trash),
    (SystemTool::Settings, Glyph::Gear),
    (SystemTool::ControlPanel, Glyph::Sliders),
    (SystemTool::TaskManager, Glyph::Chart),
];

const PALETTE: [([u8; 3], [u8; 3]); 10] = [
    ([0x4a, 0x9a, 0xff], [0x1f, 0x63, 0xd6]),
    ([0x45, 0xd1, 0x7a], [0x1d, 0x9d, 0x4a]),
    ([0xff, 0xb3, 0x4d], [0xf2, 0x7a, 0x14]),
    ([0xff, 0x7a, 0x70], [0xdc, 0x3b, 0x30]),
    ([0xa8, 0x8d, 0xff], [0x6b, 0x44, 0xd8]),
    ([0x4f, 0xd8, 0xe6], [0x17, 0x9f, 0xb2]),
    ([0xff, 0x8f, 0xbf], [0xe0, 0x3f, 0x83]),
    ([0xff, 0xd6, 0x4d], [0xe0, 0xa8, 0x12]),
    ([0x9a, 0xa7, 0xb8], [0x62, 0x70, 0x82]),
    ([0x7c, 0x8c, 0xff], [0x41, 0x52, 0xc8]),
];

fn target(at: At, name: &str) -> Target {
    let display = Display {
        name: Some(name.to_owned()),
        ..Display::default()
    };
    match at {
        At::File(path) => Target::File {
            path: path.to_owned(),
            display,
        },
        At::Folder(path) => Target::Folder {
            path: path.to_owned(),
            display,
        },
        At::Url(url) => Target::Url {
            url: url.to_owned(),
            display,
        },
    }
}

fn demo(tab_bar: TabBarPos, icon_size: u32) -> Demo {
    let mut demo = Demo {
        layout: Layout::default(),
        scan: Vec::new(),
        icons: HashMap::new(),
    };
    demo.layout.panel = Panel { tab_bar, icon_size };
    let mut ids = IdGenerator::new();

    let register = |demo: &mut Demo, target: &Target, kind: Glyph, color: usize| {
        demo.icons.insert(
            target.identity_key(),
            DemoIcon {
                plate: Plate::Tinted(PALETTE[color].0, PALETTE[color].1),
                glyph: glyph(kind),
            },
        );
    };
    for (name, entries) in [("常用", COMMON), ("工具", TOOLS)] {
        let tab_id = layout_ops::create_tab(&mut demo.layout, &mut ids);
        layout_ops::rename_tab(&mut demo.layout, &tab_id, name.to_owned()).expect("改名不应失败");
        for (name, at, kind, color) in entries {
            let target = target(*at, name);
            register(&mut demo, &target, *kind, *color);
            layout_ops::add_target_to_tab(&mut demo.layout, &tab_id, &target, &mut ids)
                .expect("加入分页不应失败");
        }
    }
    for (name, at, kind, color) in LIBRARY {
        let target = target(*at, name);
        register(&mut demo, &target, *kind, *color);
        demo.scan.push(ScannedTarget {
            target,
            name: (*name).to_owned(),
            source: LibrarySource::UserStartMenu,
        });
    }
    for (tool, kind) in SYSTEM_TOOLS {
        // 系统工具在网格里的 identity 是 `system_entry_id`（带前缀），不能用 `target.identity_key()`
        demo.icons.insert(
            system_entry_id(*tool),
            DemoIcon {
                plate: Plate::Tile,
                glyph: glyph(*kind),
            },
        );
    }
    demo
}

fn fill(demo: &Demo, icon_size: u32) {
    let px = icon_size * RENDER;
    fill_icons_with(&[], |identity, _, _| {
        let icon = demo.icons.get(identity)?;
        let painted = PAINTED.with(|cell| match cell.borrow_mut().entry(identity.to_owned()) {
            Entry::Occupied(e) => e.get().clone(),
            Entry::Vacant(e) => e.insert(paint(icon, px)).clone(),
        });
        Some(painted)
    });
}

// ---- 示意图标 ----

struct DemoIcon {
    plate: Plate,
    glyph: Node,
}

enum Plate {
    Tinted([u8; 3], [u8; 3]),
    /// 模仿界面给动作类系统工具画的浅灰底占位
    Tile,
}

#[derive(Clone, Copy)]
enum Glyph {
    Envelope,
    Calendar,
    Photo,
    Music,
    Compass,
    Sun,
    Note,
    Calculator,
    Terminal,
    Clock,
    Folder,
    Mic,
    Cloud,
    Monitor,
    Gear,
    Sliders,
    Chart,
    Trash,
}

type P = [f32; 2];

/// 有向距离形状，坐标以图标边长为 1；`stroke > 0` 时画空心描边
#[derive(Clone, Copy)]
enum Shape {
    Circle { c: P, r: f32, stroke: f32 },
    RoundRect { c: P, h: P, r: f32, stroke: f32 },
    Line { a: P, b: P, r: f32 },
    Tri([P; 3]),
}

enum Node {
    One(Shape),
    Union(Vec<Node>),
    /// 前者减去后者
    Cut(Box<Node>, Box<Node>),
    /// 前者裁在后者里
    Clip(Box<Node>, Box<Node>),
}

fn glyph(kind: Glyph) -> Node {
    const W: f32 = STROKE;
    const T: f32 = 0.023;
    match kind {
        Glyph::Envelope => merge(vec![
            frame([0.5, 0.5], [0.24, 0.17], 0.035, W),
            line([0.29, 0.38], [0.5, 0.55], T),
            line([0.71, 0.38], [0.5, 0.55], T),
        ]),
        Glyph::Calendar => merge(vec![
            frame([0.5, 0.53], [0.22, 0.2], 0.04, W),
            line([0.28, 0.47], [0.72, 0.47], T),
            line([0.38, 0.27], [0.38, 0.37], T),
            line([0.62, 0.27], [0.62, 0.37], T),
            disc([0.59, 0.63], 0.04),
        ]),
        Glyph::Photo => merge(vec![
            frame([0.5, 0.5], [0.22, 0.17], 0.035, W),
            disc([0.41, 0.43], 0.035),
            clip(
                merge(vec![
                    tri([[0.29, 0.65], [0.46, 0.44], [0.60, 0.65]]),
                    tri([[0.50, 0.65], [0.63, 0.50], [0.73, 0.65]]),
                ]),
                solid([0.5, 0.5], [0.22, 0.17], 0.035),
            ),
        ]),
        Glyph::Music => merge(vec![
            disc([0.36, 0.66], 0.06),
            disc([0.65, 0.62], 0.06),
            line([0.42, 0.66], [0.42, 0.35], T),
            line([0.71, 0.62], [0.71, 0.31], T),
            line([0.42, 0.34], [0.71, 0.30], 0.04),
        ]),
        Glyph::Compass => merge(vec![
            ring([0.5, 0.5], 0.23, W),
            cut(
                tri([[0.5, 0.29], [0.63, 0.62], [0.37, 0.62]]),
                tri([[0.5, 0.485], [0.542, 0.57], [0.458, 0.57]]),
            ),
        ]),
        Glyph::Sun => {
            let mut parts = vec![ring([0.5, 0.5], 0.105, 0.05)];
            for k in 0..8 {
                let (s, c) = (k as f32 * std::f32::consts::PI / 4.0).sin_cos();
                parts.push(line(
                    [0.5 + 0.185 * c, 0.5 + 0.185 * s],
                    [0.5 + 0.245 * c, 0.5 + 0.245 * s],
                    T,
                ));
            }
            merge(parts)
        }
        Glyph::Note => merge(vec![
            frame([0.5, 0.5], [0.19, 0.23], 0.045, W),
            line([0.39, 0.41], [0.61, 0.41], T),
            line([0.39, 0.52], [0.61, 0.52], T),
            line([0.39, 0.63], [0.53, 0.63], T),
        ]),
        Glyph::Calculator => merge(vec![
            frame([0.5, 0.5], [0.17, 0.22], 0.045, W),
            solid([0.5, 0.375], [0.09, 0.05], 0.012),
            disc([0.42, 0.55], 0.028),
            disc([0.58, 0.55], 0.028),
            disc([0.42, 0.67], 0.028),
            disc([0.58, 0.67], 0.028),
        ]),
        Glyph::Terminal => merge(vec![
            frame([0.5, 0.5], [0.23, 0.18], 0.05, W),
            line([0.35, 0.4], [0.46, 0.5], T),
            line([0.46, 0.5], [0.35, 0.6], T),
            line([0.53, 0.61], [0.66, 0.61], T),
        ]),
        Glyph::Clock => merge(vec![
            ring([0.5, 0.5], 0.23, W),
            line([0.5, 0.5], [0.5, 0.36], T),
            line([0.5, 0.5], [0.61, 0.56], T),
        ]),
        Glyph::Folder => merge(vec![
            frame([0.5, 0.54], [0.24, 0.17], 0.04, W),
            line([0.26, 0.39], [0.26, 0.33], T),
            line([0.26, 0.33], [0.42, 0.33], T),
            line([0.42, 0.33], [0.42, 0.39], T),
        ]),
        Glyph::Mic => merge(vec![
            frame([0.5, 0.42], [0.085, 0.14], 0.085, W),
            clip(
                ring([0.5, 0.5], 0.18, W),
                solid([0.5, 0.64], [0.3, 0.14], 0.0),
            ),
            line([0.5, 0.68], [0.5, 0.74], T),
            line([0.38, 0.76], [0.62, 0.76], T),
        ]),
        Glyph::Cloud => merge(vec![
            disc([0.42, 0.55], 0.105),
            disc([0.55, 0.47], 0.135),
            disc([0.66, 0.57], 0.095),
            solid([0.53, 0.59], [0.155, 0.075], 0.0),
        ]),
        Glyph::Monitor => merge(vec![
            frame([0.5, 0.44], [0.23, 0.16], 0.035, W),
            line([0.5, 0.65], [0.5, 0.71], T),
            line([0.36, 0.73], [0.64, 0.73], T),
        ]),
        Glyph::Gear => {
            let mut parts = vec![ring([0.5, 0.5], 0.135, 0.062)];
            for k in 0..8 {
                let (s, c) = (k as f32 * std::f32::consts::PI / 4.0).sin_cos();
                parts.push(line(
                    [0.5 + 0.12 * c, 0.5 + 0.12 * s],
                    [0.5 + 0.235 * c, 0.5 + 0.235 * s],
                    0.036,
                ));
            }
            merge(parts)
        }
        Glyph::Sliders => merge(vec![
            line([0.27, 0.39], [0.73, 0.39], T),
            line([0.27, 0.61], [0.73, 0.61], T),
            disc([0.61, 0.39], 0.055),
            disc([0.39, 0.61], 0.055),
        ]),
        Glyph::Chart => merge(vec![
            solid([0.37, 0.585], [0.037, 0.095], 0.018),
            solid([0.5, 0.5], [0.037, 0.18], 0.018),
            solid([0.63, 0.445], [0.037, 0.235], 0.018),
        ]),
        Glyph::Trash => merge(vec![
            frame([0.5, 0.56], [0.13, 0.155], 0.03, W),
            line([0.30, 0.375], [0.70, 0.375], T),
            line([0.44, 0.31], [0.56, 0.31], T),
            line([0.44, 0.47], [0.44, 0.645], 0.012),
            line([0.56, 0.47], [0.56, 0.645], 0.012),
        ]),
    }
}

fn disc(c: P, r: f32) -> Node {
    Node::One(Shape::Circle { c, r, stroke: 0.0 })
}

fn ring(c: P, r: f32, stroke: f32) -> Node {
    Node::One(Shape::Circle { c, r, stroke })
}

fn solid(c: P, h: P, r: f32) -> Node {
    Node::One(Shape::RoundRect {
        c,
        h,
        r,
        stroke: 0.0,
    })
}

fn frame(c: P, h: P, r: f32, stroke: f32) -> Node {
    Node::One(Shape::RoundRect { c, h, r, stroke })
}

fn line(a: P, b: P, r: f32) -> Node {
    Node::One(Shape::Line { a, b, r })
}

fn tri(v: [P; 3]) -> Node {
    Node::One(Shape::Tri(v))
}

fn merge(parts: Vec<Node>) -> Node {
    Node::Union(parts)
}

fn cut(a: Node, b: Node) -> Node {
    Node::Cut(Box::new(a), Box::new(b))
}

fn clip(a: Node, b: Node) -> Node {
    Node::Clip(Box::new(a), Box::new(b))
}

fn paint(icon: &DemoIcon, px: u32) -> RgbaIcon {
    // (底色半边长, 圆角, 符号缩放, 线条加粗量)
    let (half, radius, scale, thicken) = match icon.plate {
        Plate::Tinted(..) => (0.46, 0.2, 1.0, 0.0),
        // 占位灰符号缩小到 0.44*0.72 后，原本按满格定的线宽会变细，要补回界面矢量图标的约 1.7px 粗细
        Plate::Tile => {
            let scale = 0.44 * 0.72;
            (
                0.5,
                18.0 / 64.0,
                scale,
                (1.7 * RENDER as f32 - STROKE * scale * px as f32) / 2.0,
            )
        }
    };
    let mut pixels = Vec::with_capacity((px * px * 4) as usize);
    let unit = 1.0 / px as f32;
    for y in 0..px {
        for x in 0..px {
            let p = [(x as f32 + 0.5) * unit, (y as f32 + 0.5) * unit];
            let (plate, ink): ([f32; 3], [f32; 3]) = match icon.plate {
                Plate::Tinted(top, bottom) => {
                    let t = (p[0] + p[1]) / 2.0;
                    let mix = |i: usize| top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * t;
                    ([mix(0), mix(1), mix(2)], [255.0; 3])
                }
                Plate::Tile => ([228.0, 228.0, 230.0], [110.0, 110.0, 115.0]),
            };
            let alpha = cover(sd_round_rect(p, [0.5, 0.5], [half; 2], radius) * px as f32);
            // q 已除过 scale，距离要乘回 scale 才是以像素为单位的真实距离
            let q = [(p[0] - 0.5) / scale + 0.5, (p[1] - 0.5) / scale + 0.5];
            let inked = cover(sd_node(&icon.glyph, q) * scale * px as f32 - thicken);
            let channel = |i: usize| (plate[i] + (ink[i] - plate[i]) * inked).round() as u8;
            pixels.extend_from_slice(&[
                channel(0),
                channel(1),
                channel(2),
                (alpha * 255.0).round() as u8,
            ]);
        }
    }
    RgbaIcon::new(px, px, pixels)
}

fn cover(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

fn sd_node(node: &Node, p: P) -> f32 {
    match node {
        Node::One(shape) => sd_shape(shape, p),
        Node::Union(parts) => parts
            .iter()
            .map(|part| sd_node(part, p))
            .fold(f32::MAX, f32::min),
        Node::Cut(a, b) => sd_node(a, p).max(-sd_node(b, p)),
        Node::Clip(a, b) => sd_node(a, p).max(sd_node(b, p)),
    }
}

fn sd_shape(shape: &Shape, p: P) -> f32 {
    match *shape {
        Shape::Circle { c, r, stroke } => {
            let d = dist(p, c) - r;
            if stroke > 0.0 {
                d.max(-(dist(p, c) - (r - stroke)))
            } else {
                d
            }
        }
        Shape::RoundRect { c, h, r, stroke } => {
            let d = sd_round_rect(p, c, h, r);
            if stroke > 0.0 {
                d.max(-sd_round_rect(
                    p,
                    c,
                    [h[0] - stroke, h[1] - stroke],
                    (r - stroke).max(0.0),
                ))
            } else {
                d
            }
        }
        Shape::Line { a, b, r } => {
            let pa = [p[0] - a[0], p[1] - a[1]];
            let ba = [b[0] - a[0], b[1] - a[1]];
            let h =
                ((pa[0] * ba[0] + pa[1] * ba[1]) / (ba[0] * ba[0] + ba[1] * ba[1])).clamp(0.0, 1.0);
            dist(p, [a[0] + ba[0] * h, a[1] + ba[1] * h]) - r
        }
        Shape::Tri(v) => {
            let g = [
                (v[0][0] + v[1][0] + v[2][0]) / 3.0,
                (v[0][1] + v[1][1] + v[2][1]) / 3.0,
            ];
            let mut d = f32::MIN;
            for i in 0..3 {
                let (a, b) = (v[i], v[(i + 1) % 3]);
                let e = [b[0] - a[0], b[1] - a[1]];
                let len = e[0].hypot(e[1]);
                let mut n = [-e[1] / len, e[0] / len];
                if (g[0] - a[0]) * n[0] + (g[1] - a[1]) * n[1] > 0.0 {
                    n = [-n[0], -n[1]];
                }
                d = d.max((p[0] - a[0]) * n[0] + (p[1] - a[1]) * n[1]);
            }
            d
        }
    }
}

fn dist(a: P, b: P) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn sd_round_rect(p: P, c: P, h: P, r: f32) -> f32 {
    let q = [
        (p[0] - c[0]).abs() - h[0] + r,
        (p[1] - c[1]).abs() - h[1] + r,
    ];
    q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0) - r
}
