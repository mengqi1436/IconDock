//! 界面快照：不开真实窗口，在内存里把面板画成图片。
//!
//! 用来在不能弹窗的环境里（用户正在用电脑）检查布局、字体与配色。平台层只负责给每个
//! 组件一块可以画的区域，不创建任何系统窗口；数据用 [`FakePlatform`] 与临时目录安排。
//! 图片写到 `target/tmp/panel-snapshots/`，不进仓库。
//!
//! 这个进程里没有事件循环，后台线程回传的东西（扫描结果、图标）到不了主线程，
//! 所以扫描结果由这里直接交给状态，图标由这里直接填进缓存。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, Model, PhysicalSize, Rgb8Pixel, SharedPixelBuffer};

use icondock_core::fake::{FakePlatform, FakeState};
use icondock_core::layout_ops;
use icondock_core::library::TypeFilter;
use icondock_core::model::{
    Display, IdGenerator, Layout, Panel, Settings, TabBarPos, Target, Theme,
};
use icondock_core::platform::{DataDirs, LaunchRequest, LibrarySource, RgbaIcon, ScannedTarget};
use icondock_core::storage;

use super::actions::system_entry_id;
use super::attach;
use super::icons::IconKey;
use crate::geometry::JsonGeometryStore;
use crate::panel::PopupCounter;
use crate::App;

thread_local! {
    /// 主面板的内存窗口。建面板前把 [`NEXT_IS_MAIN`] 置位，紧接着创建的那个窗口就是它
    static MAIN_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static NEXT_IS_MAIN: Cell<bool> = const { Cell::new(false) };
    /// 本线程是否已经装过平台
    static PLATFORM_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// 只负责"给组件一块可以画的区域"的平台，并把主面板的句柄记下来。
struct SnapshotPlatform {
    start: Instant,
}

impl Platform for SnapshotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        // 不能按"最先创建的"来找主面板：上一个面板的添加窗口可能还留着记录
        if NEXT_IS_MAIN.with(|flag| flag.replace(false)) {
            MAIN_WINDOW.with(|cell| {
                *cell.borrow_mut() = Some(window.clone());
            });
        }
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// 建任何组件之前先调用这个。
///
/// Slint 把平台上下文按线程存放：`set_platform` 只对调用它的线程生效，别的线程里
/// 创建组件会落到真实的窗口后端上去。测试各自跑在独立线程里，所以每线程装一份。
fn install_platform() {
    if PLATFORM_INSTALLED.with(|flag| flag.replace(true)) {
        return;
    }
    slint::platform::set_platform(Box::new(SnapshotPlatform {
        start: Instant::now(),
    }))
    .expect("装快照平台不应失败");
}

fn snapshot_dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/panel-snapshots");
    std::fs::create_dir_all(&dir).expect("建快照目录不应失败");
    dir
}

/// 系统里一定有的文件，拿来做样例。路径真实存在，条目才不会被当成失效。
const SYSTEM_FILES: [&str; 9] = [
    r"C:\Windows\explorer.exe",
    r"C:\Windows\regedit.exe",
    r"C:\Windows\System32\cmd.exe",
    r"C:\Windows\System32\mmc.exe",
    r"C:\Windows\System32\msinfo32.exe",
    r"C:\Windows\System32\winver.exe",
    r"C:\Windows\System32\charmap.exe",
    r"C:\Windows\System32\Taskmgr.exe",
    r"C:\Windows\System32\cleanmgr.exe",
];

/// 一个指定了显示名的文件目标。
fn file_target(name: &str, path: &str) -> Target {
    Target::File {
        path: path.to_owned(),
        display: Display {
            name: Some(name.to_owned()),
            ..Display::default()
        },
    }
}

/// 样例布局：两个用户分页，名称有中英文与长短之分，便于看截断与对齐。
/// 另有一个文件夹、一个目标已不存在的条目（失效样式）。
fn sample_layout(tab_bar: TabBarPos, icon_size: u32) -> Layout {
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    layout.panel = Panel { tab_bar, icon_size };

    let names = [
        "微信",
        "Visual Studio Code",
        "浏览器",
        "7-Zip",
        "一个名字特别特别长的程序用来测试省略",
        "记事本",
        "计算器",
        "终端",
        "图片查看器",
    ];
    let mut common: Vec<Target> = SYSTEM_FILES
        .iter()
        .zip(names)
        .map(|(path, name)| file_target(name, path))
        .collect();
    common.push(Target::Folder {
        path: r"C:\Windows".to_owned(),
        display: Display {
            name: Some("Windows".to_owned()),
            ..Display::default()
        },
    });
    common.push(file_target("已卸载的程序", r"C:\Apps\Gone\gone.exe"));
    let tools = [
        file_target("任务管理器", r"C:\Windows\System32\Taskmgr.exe"),
        file_target("设备管理器", r"C:\Windows\System32\devmgmt.msc"),
    ];

    let tabs: [(&str, Vec<Target>); 2] = [("常用", common), ("工具", tools.to_vec())];
    for (name, targets) in tabs {
        let tab_id = layout_ops::create_tab(&mut layout, &mut ids);
        layout_ops::rename_tab(&mut layout, &tab_id, name.to_owned()).expect("改名不应失败");
        for target in &targets {
            layout_ops::add_target_to_tab(&mut layout, &tab_id, target, &mut ids)
                .expect("加入分页不应失败");
        }
    }
    layout
}

/// 样例扫描结果：几条还没加入任何分页的应用库条目，搜索时才会出现。
fn sample_scan() -> Vec<ScannedTarget> {
    let url = |name: &str, url: &str| ScannedTarget {
        target: Target::Url {
            url: url.to_owned(),
            display: Display::default(),
        },
        name: name.to_owned(),
        source: LibrarySource::UserStartMenu,
    };
    let old = ScannedTarget {
        target: Target::File {
            path: r"C:\Apps\WeChat Old\WeChat.exe".to_owned(),
            display: Display::default(),
        },
        name: "微信（旧版）".to_owned(),
        source: LibrarySource::UserStartMenu,
    };
    vec![
        url(
            "微信开发者工具",
            "https://developers.weixin.qq.com/miniprogram/dev/devtools/download.html",
        ),
        url("微信公众平台", "https://mp.weixin.qq.com"),
        url("WeChat", "https://www.wechat.com"),
        old,
        url("Visual Studio", "https://visualstudio.microsoft.com"),
    ]
}

/// 建一个带样例数据的面板。调用方用自己的临时目录守着 `dir`。
/// 返回的面板、内存窗口与假平台都归调用方，测试借假平台查看启动请求。
fn build_panel(
    dir: &Path,
    layout: &Layout,
    settings: &Settings,
    scan: &[ScannedTarget],
) -> (App, Rc<MinimalSoftwareWindow>, Arc<FakePlatform>) {
    storage::save_layout(dir, layout).expect("写布局不应失败");
    storage::save_settings(dir, settings).expect("写设置不应失败");

    let platform = Arc::new(FakePlatform::new(FakeState {
        dirs: Some(DataDirs {
            config: dir.to_path_buf(),
            local: dir.to_path_buf(),
            logs: dir.to_path_buf(),
        }),
        ..FakeState::default()
    }));
    NEXT_IS_MAIN.with(|flag| flag.set(true));
    let app = App::new().expect("创建面板不应失败");
    let window = MAIN_WINDOW
        .with(|cell| cell.borrow_mut().take())
        .expect("创建面板时应已建好主窗口");
    attach(
        &app,
        Arc::clone(&platform) as Arc<dyn icondock_core::platform::Platform>,
        PopupCounter::shared(),
        JsonGeometryStore::new(dir),
    )
    .expect("接线不应失败");

    super::dispatch(|st| st.apply_scan(scan.to_vec()));
    fill_icons(&[]);
    (app, window, platform)
}

/// 等后台线程把启动请求记下来，最多等几秒。
fn wait_for_launch(platform: &FakePlatform) -> LaunchRequest {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(request) = platform.with_state(|st| st.launches.last().cloned()) {
            return request;
        }
        assert!(Instant::now() < deadline, "没有等到启动请求");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 把图标直接填进缓存并刷新到界面上。`skip` 里的片段若出现在条目的标识里，
/// 这一条就不给图标，用来看占位的样子。
fn fill_icons(skip: &[&str]) {
    super::dispatch(|st| {
        let size = st.phys_icon_size();
        // 网格里的条目，加上搜索结果里来自应用库的条目
        let mut keys: Vec<(IconKey, String)> = st
            .identity_cells
            .keys()
            .map(|identity| {
                (
                    IconKey::new(identity.clone(), size, ""),
                    identity.to_owned(),
                )
            })
            .collect();
        for &lib in &st.hits_library_index {
            if let Some(item) = st.library.get(lib) {
                let variant = item
                    .target
                    .display()
                    .and_then(|d| d.icon.clone())
                    .unwrap_or_default();
                let identity = item.target.identity_key();
                keys.push((IconKey::new(identity.clone(), size, variant), identity));
            }
        }

        let mut images = Vec::new();
        for (i, (key, identity)) in keys.iter().enumerate() {
            if skip.iter().any(|frag| identity.contains(frag)) {
                continue;
            }
            images.push((key.clone(), super::to_image(&rounded_icon(size, i))));
        }
        for (key, image) in images {
            st.icon_cache.insert(key.clone(), image.clone());
            st.spread_icon(&key.identity, image);
        }
        st.refresh_rows();
    });
}

/// 切到某个标签。切分页会重新发起图标提取，结果回不来，所以要补填。
fn select_tab(app: &App, index: i32, skip: &[&str]) {
    app.invoke_tab_selected(index);
    fill_icons(skip);
}

/// 圆角色块，几种颜色轮换，只求图标之间能分辨。
fn rounded_icon(size: u32, color_index: usize) -> RgbaIcon {
    const COLORS: [[u8; 3]; 6] = [
        [0x2d, 0x7d, 0x46],
        [0x2b, 0x6c, 0xb0],
        [0xb0, 0x4a, 0x2b],
        [0x6a, 0x3d, 0x9a],
        [0x9a, 0x7a, 0x1f],
        [0x1f, 0x8a, 0x8a],
    ];
    let [r, g, b] = COLORS[color_index % COLORS.len()];
    let inset = (size / 8).max(1);
    let radius = size / 5;
    // 左右、上下两侧圆角的圆心
    let (left, top) = (inset + radius, inset + radius);
    let (right, bottom) = (size - inset - radius, size - inset - radius);

    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // 到最近的圆角圆心的距离不超过半径就在圆角矩形里
            let cx = x.clamp(left, right);
            let cy = y.clamp(top, bottom);
            let dx = x as i64 - cx as i64;
            let dy = y as i64 - cy as i64;
            let inside = (inset..size - inset).contains(&x)
                && (inset..size - inset).contains(&y)
                && dx * dx + dy * dy <= (radius * radius) as i64;
            if inside {
                pixels.extend_from_slice(&[r, g, b, 255]);
            } else {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    RgbaIcon::new(size, size, pixels)
}

/// 把面板显示出来并画稳。建好面板之后、弹出任何东西之前先调用一次。
///
/// 内存窗口显示之后尺寸是 0x0，必须给它面板的默认尺寸，否则什么都画不出来，
/// 弹出来的对话框也会按 0x0 去摆位置。不换成别的尺寸：没有事件循环，尺寸一变，
/// 面板里的边框、圆角和内容会新旧尺寸混在一起，画出来的图不可信。
/// 缩小窗口后的布局留给人工验证。
fn show_panel(app: &App, window: &MinimalSoftwareWindow) {
    app.show().expect("在内存窗口上显示不应失败");
    app.window()
        .set_size(PhysicalSize::new(PANEL_WIDTH, PANEL_HEIGHT));
    draw_twice(window, "显示");
}

/// 画两遍并取后一遍：第一遍是为了触发布局与"宽度变了"的回调，第二遍才稳定。
fn draw_twice(
    window: &MinimalSoftwareWindow,
    name: &str,
) -> SharedPixelBuffer<PremultipliedRgbaColor> {
    let mut shot = None;
    for _ in 0..2 {
        window.request_redraw();
        let mut buffer =
            SharedPixelBuffer::<PremultipliedRgbaColor>::new(PANEL_WIDTH, PANEL_HEIGHT);
        let drawn = window.draw_if_needed(|renderer| {
            renderer.render(buffer.make_mut_slice(), PANEL_WIDTH as usize);
        });
        assert!(drawn, "{name}：没有画出任何东西");
        shot = Some(buffer);
    }
    shot.expect("至少画了一遍")
}

/// 面板的默认尺寸，与 app.slint 里根组件的 width / height 一致
const PANEL_WIDTH: u32 = 720;
const PANEL_HEIGHT: u32 = 520;

/// 画一张图存成 PNG，并把合成好的画面返回给调用方检查。
///
/// 渲染用的是带透明通道的画布，画完再合成到一层背景上。背景取 Mica 的大致亮度
/// （真实颜色随壁纸变化，这里只求观感接近），四周再留一圈桌面色，圆角和边框才看得出。
fn snapshot(
    window: &MinimalSoftwareWindow,
    name: &str,
    light: bool,
) -> SharedPixelBuffer<Rgb8Pixel> {
    let shot = draw_twice(window, name);
    let composed = composite(&shot, if light { MICA_LIGHT } else { MICA_DARK });

    let path = snapshot_dir().join(format!("{name}.png"));
    write_png(&path, &composed);
    eprintln!(
        "[快照] {name} {}x{} → {}",
        PANEL_WIDTH,
        PANEL_HEIGHT,
        path.display()
    );
    composed
}

/// 输出图片四周留出的边距
const MARGIN: u32 = 24;
/// 面板以外的桌面色
const DESKTOP: [u8; 3] = [0x5a, 0x7d, 0x9a];
/// 深色模式下的 Mica
const MICA_DARK: [u8; 3] = [0x2b, 0x2b, 0x2b];
/// 浅色模式下的 Mica
const MICA_LIGHT: [u8; 3] = [0xe4, 0xe4, 0xe4];

/// 把带透明通道的画面按"源在背景之上"合成。
///
/// 渲染器在不透明画布上会把半透明颜色压在黑色上，画出来的图比真实效果暗得多，
/// 所以这里保留透明通道，由本函数决定底下是什么颜色。
fn composite(
    shot: &SharedPixelBuffer<PremultipliedRgbaColor>,
    mica: [u8; 3],
) -> SharedPixelBuffer<Rgb8Pixel> {
    let (w, h) = (shot.width(), shot.height());
    let mut out = SharedPixelBuffer::<Rgb8Pixel>::new(w + 2 * MARGIN, h + 2 * MARGIN);
    let stride = out.width();
    let pixels = out.make_mut_slice();
    pixels.fill(Rgb8Pixel::new(DESKTOP[0], DESKTOP[1], DESKTOP[2]));
    for (i, p) in shot.as_slice().iter().enumerate() {
        // 窗口圆角之外完全透明，保留桌面色
        if p.alpha < 128 {
            continue;
        }
        let x = MARGIN + (i as u32 % w);
        let y = MARGIN + (i as u32 / w);
        // 画面是预乘的：直接加，背景按剩余的透明度补
        let a = p.alpha as u32;
        let over = |fg: u8, bg: u8| (fg as u32 + bg as u32 * (255 - a) / 255) as u8;
        pixels[(y * stride + x) as usize] = Rgb8Pixel::new(
            over(p.red, mica[0]),
            over(p.green, mica[1]),
            over(p.blue, mica[2]),
        );
    }
    out
}

fn write_png(path: &Path, buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let mut bytes = Vec::with_capacity((buffer.width() * buffer.height() * 3) as usize);
    for pixel in buffer.as_slice() {
        bytes.extend_from_slice(&[pixel.r, pixel.g, pixel.b]);
    }
    let file = std::fs::File::create(path).expect("建图片文件不应失败");
    let mut encoder = png::Encoder::new(file, buffer.width(), buffer.height());
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("写 PNG 头不应失败");
    writer
        .write_image_data(&bytes)
        .expect("写 PNG 数据不应失败");
}

/// 数一块区域里"当前标签的底色"有几个像素。坐标是面板内的，不含边距。
///
/// 深色主题下，面板底叠在 Mica 上亮度约 20，当前标签的底再叠一层白，亮度约 48。
/// 样例图标全是彩色、文字比这亮得多，都不会被算进来。
fn count_tab_active(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
) -> usize {
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = buffer.as_slice()[((y + MARGIN) * buffer.width() + x + MARGIN) as usize];
            let near = |a: u8, b: u8| a.abs_diff(b) < 6;
            if (38..64).contains(&p.r) && near(p.r, p.g) && near(p.g, p.b) {
                count += 1;
            }
        }
    }
    count
}

/// 当前标签的胶囊在顶部标签栏那一带（y 4 到 32），面板中部那一带没有它。
/// 当前是第几个标签不限，所以数的是整行。
fn assert_tab_bar_on_top(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let width = buffer.width() - 2 * MARGIN;
    let in_bar = count_tab_active(buffer, 0, width, 6, 30);
    assert!(
        in_bar > 1000,
        "顶部标签栏里应当有当前标签的底色，实际只有 {in_bar} 个像素"
    );
    // 两个样例分页在 720 宽下都是前两行放完，y 244 到 276 这一带只有面板底。
    // 左右各让开 4px：窗口一圈细线边框的亮度和标签底色相同
    let mid = count_tab_active(buffer, 4, width - 4, 244, 276);
    assert!(
        mid < 20,
        "面板中部不该出现标签栏（只写尺寸不写坐标会被摆到正中间），实际有 {mid} 个像素"
    );
}

/// 当前标签的胶囊在左侧标签栏那一带（x 8 到 124），内容区顶部那一带没有它。
fn assert_tab_bar_on_left(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let height = buffer.height() - 2 * MARGIN;
    let in_bar = count_tab_active(buffer, 10, 122, 0, height);
    assert!(
        in_bar > 500,
        "左侧标签栏里应当有当前标签的底色，实际只有 {in_bar} 个像素"
    );
    // 720 宽的面板，132 宽的标签栏若被居中会落在 x 294 到 426
    let miscentered = count_tab_active(buffer, 296, 424, 10, 38);
    assert!(
        miscentered < 20,
        "内容区顶部不该出现标签栏（只写尺寸不写坐标会被摆到正中间），实际有 {miscentered} 个像素"
    );
}

#[test]
fn render_panel_snapshots() {
    install_platform();

    // 场景一：默认外观。顶部标签栏、图标 64，依次看系统工具分页与两个用户分页。
    // "浏览器"故意不给图标，连同失效的那一条一起看占位与角标
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, window, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &Settings::default(),
            &sample_scan(),
        );
        show_panel(&app, &window);
        let shot = snapshot(&window, "01-system-tab-top-64", false);
        assert_tab_bar_on_top(&shot);
        select_tab(&app, 1, &["cmd.exe", "gone"]);
        let shot = snapshot(&window, "02-user-tab-top-64", false);
        assert_tab_bar_on_top(&shot);
        select_tab(&app, 2, &["gone"]);
        snapshot(&window, "03-small-tab-top-64", false);

        // 搜索覆盖层：用拼音首字母搜
        app.set_search_query("wx".into());
        app.invoke_search_query_changed("wx".into());
        fill_icons(&["wechat old"]);
        let hits = app.get_search_hits().row_count();
        assert!(hits >= 3, "搜索 wx 应当命中多条，实际 {hits} 条");
        snapshot(&window, "04-search-overlay", false);
    }

    // 场景二：左侧标签栏，图标 96
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            icon_size: 96,
            tab_bar: TabBarPos::Left,
            ..Settings::default()
        };
        let (app, window, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Left, 96),
            &settings,
            &sample_scan(),
        );
        show_panel(&app, &window);
        select_tab(&app, 1, &[]);
        let shot = snapshot(&window, "05-user-tab-left-96", false);
        assert_tab_bar_on_left(&shot);
    }

    // 场景三：浅色主题
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: Theme::Light,
            ..Settings::default()
        };
        let (app, window, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_panel(&app, &window);
        select_tab(&app, 1, &["gone"]);
        snapshot(&window, "06-user-tab-light", true);

        app.set_search_query("wx".into());
        app.invoke_search_query_changed("wx".into());
        fill_icons(&[]);
        snapshot(&window, "07-search-light", true);
    }

    // 场景四：关机前的确认框，应当在面板正中
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, window, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &Settings::default(),
            &sample_scan(),
        );
        show_panel(&app, &window);
        app.invoke_entry_activated(
            system_entry_id(icondock_core::model::SystemTool::Shutdown).into(),
        );
        let shot = snapshot(&window, "08-confirm-dialog", false);
        assert_dialog_centered(&shot);
    }
}

/// 确认框（340x168）盖在面板正中。取它四边的留白处来看：留白处没有文字，
/// 颜色就是对话框的实底；再看面板四边与四角，都还是面板底。
fn assert_dialog_centered(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let (w, h) = (PANEL_WIDTH as i32, PANEL_HEIGHT as i32);
    let (dw, dh) = (340, 168);
    let left = (w - dw) / 2;
    let top = (h - dh) / 2;
    // 对话框的实底（28）比面板底（18）亮
    let is_dialog = |x: i32, y: i32| {
        let x = (x + MARGIN as i32) as u32;
        let y = (y + MARGIN as i32) as u32;
        let p = buffer.as_slice()[(y * buffer.width() + x) as usize];
        p.r > 24 && p.r < 40
    };
    assert!(is_dialog(w / 2, top + 8), "确认框的上边应当在面板中部");
    assert!(is_dialog(w / 2, top + dh - 8), "确认框的下边应当在面板中部");
    assert!(is_dialog(left + 8, h / 2), "确认框的左边应当在面板中部偏左");
    assert!(
        is_dialog(left + dw - 8, h / 2),
        "确认框的右边应当在面板中部偏右"
    );
    for (x, y) in [
        (10, 10),
        (w - 10, 10),
        (10, h - 10),
        (w - 10, h - 10),
        (10, h / 2),
        (w / 2, 10),
    ] {
        assert!(!is_dialog(x, y), "面板 ({x},{y}) 处不该是确认框");
    }
}

/// 搜索结果的序号是它在结果列表里的位置：界面高亮、上下键、回车启动靠它对齐。
/// 曾经填的是应用库里的下标，高亮的行和回车启动的行对不上。
#[test]
fn 搜索结果的序号是它在列表里的位置() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _window, platform) = build_panel(
        dir.path(),
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );

    app.set_search_query("wx".into());
    app.invoke_search_query_changed("wx".into());
    let hits = app.get_search_hits();
    let count = hits.row_count();
    assert!(count >= 3, "样例应当搜出至少三条，实际 {count} 条");
    for i in 0..count {
        let hit = hits.row_data(i).expect("结果行应当取得到");
        assert_eq!(hit.index, i as i32, "第 {i} 条结果的序号应当是 {i}");
    }

    // 向下两次选中第三条，回车启动的应当正是它
    app.invoke_search_move(1);
    app.invoke_search_move(1);
    assert_eq!(app.get_search_selected(), 2);
    let expected = super::dispatch(|st| {
        let lib = st.hits_library_index[2];
        st.library[lib].target.clone()
    })
    .expect("状态应当已初始化");
    app.invoke_search_confirm();
    assert_eq!(wait_for_launch(&platform).target, expected);
}

/// 添加窗口里每一项的序号是它在筛选结果里的位置：点击时逻辑侧拿它去查筛选结果。
/// 填成应用库下标的话，没有筛选时恰好相等看不出来，一筛选就点 A 加 B。
#[test]
fn 添加窗口的序号是它在筛选结果里的位置() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _window, _) = build_panel(
        dir.path(),
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    // 打开添加窗口，只看网址类。样例里网址排在各个文件后面，两个序号必然不同
    super::dispatch(|st| {
        st.open_add_window();
        st.add_view.type_filter = TypeFilter::Url;
        st.refresh_add_rows();
    });
    let (shown, indices) = super::dispatch(|st| {
        let mut indices = Vec::new();
        for r in 0..st.add_rows_model.row_count() {
            let Some(row) = st.add_rows_model.row_data(r) else {
                continue;
            };
            for cell in row.cells.iter() {
                if !cell.name.is_empty() {
                    indices.push(cell.index);
                }
            }
        }
        (st.add_shown.clone(), indices)
    })
    .expect("状态应当已初始化");
    drop(app);

    assert!(
        shown.len() >= 3,
        "样例里应当有几条网址，实际 {}",
        shown.len()
    );
    assert!(
        shown.iter().any(|&lib| lib >= shown.len()),
        "样例应当让应用库下标与位置不相等，否则区分不出问题：{shown:?}"
    );
    let expected: Vec<i32> = (0..shown.len() as i32).collect();
    assert_eq!(indices, expected, "列表项的序号应当是 0、1、2…");
}
