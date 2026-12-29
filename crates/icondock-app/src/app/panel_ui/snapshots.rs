//! 内存快照夹具：不建真实窗口，在内存里把面板画成图，输出到 `target/tmp/panel-snapshots/`（不进仓库）。
//! 平台只提供一块画布；数据走 [`FakePlatform`] 和临时目录。进程没有事件循环，后台线程的扫描结果
//! 和图标回传都到不了主线程，必须在这里直接塞进状态和缓存。文档截图见 [`super::doc_shots`]。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{Model, PhysicalSize, Rgb8Pixel, SharedPixelBuffer};

use icondock_core::fake::{FakePlatform, FakeState};
use icondock_core::layout_ops;
use icondock_core::library::TypeFilter;
use icondock_core::model::{
    ColorFamily, Display, IdGenerator, Layout, Panel, Settings, TabBarPos, Target, Theme,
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
    /// 本线程创建过的全部内存窗口，按创建顺序：主面板、添加窗口、属性窗口
    static WINDOWS: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(Vec::new()) };
    static PLATFORM_INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// 快照平台时钟起点；把起点往前拨就能让过渡动画直接走完
    static CLOCK_ORIGIN: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(super) struct PanelWindows {
    pub(super) main: Rc<MinimalSoftwareWindow>,
    pub(super) add: Rc<MinimalSoftwareWindow>,
    pub(super) props: Rc<MinimalSoftwareWindow>,
}

struct SnapshotPlatform;

impl Platform for SnapshotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOWS.with(|cell| cell.borrow_mut().push(window.clone()));
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        CLOCK_ORIGIN
            .get()
            .map_or(Duration::ZERO, |origin| origin.elapsed())
    }
}

/// 建组件前必须先调。Slint 平台上下文按线程隔离，`set_platform` 只管当前线程；
/// 每个测试跑在独立线程里，不装的话那个线程建组件会落到真实窗口后端。
pub(super) fn install_platform() {
    if PLATFORM_INSTALLED.with(|flag| flag.replace(true)) {
        return;
    }
    CLOCK_ORIGIN.with(|cell| cell.set(Some(Instant::now())));
    slint::platform::set_platform(Box::new(SnapshotPlatform)).expect("装快照平台不应失败");
}

/// 把假时钟往前拨两秒再推定时器。没有事件循环推进时间，过渡动画会停在第一帧
/// （比如切分页后选中底还留在旧标签上），拨时钟才能画到动画结束的状态。
fn advance_clock() {
    if let Some(origin) = CLOCK_ORIGIN.get() {
        CLOCK_ORIGIN.set(origin.checked_sub(Duration::from_secs(2)));
    }
    slint::platform::update_timers_and_animations();
}

fn snapshot_dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/panel-snapshots");
    std::fs::create_dir_all(&dir).expect("建快照目录不应失败");
    dir
}

/// 真实存在的系统文件路径，条目才不会被误判失效；`test_support` 的清单也复用它前 9 项。
pub(super) const SYSTEM_FILES: [&str; 9] = [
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

fn file_target(name: &str, path: &str) -> Target {
    Target::File {
        path: path.to_owned(),
        display: Display {
            name: Some(name.to_owned()),
            ..Display::default()
        },
    }
}

/// 两个用户分页，条目名有中英长短之分看截断，另含一个文件夹和一个失效条目。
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

/// 往「常用」分页再加 40 个条目（共 51 个，8 列 7 行）逼网格滚动；条目太少看不出容器是否被错误居中。
pub(super) fn sample_layout_many(tab_bar: TabBarPos, icon_size: u32) -> Layout {
    let mut layout = sample_layout(tab_bar, icon_size);
    let mut ids = IdGenerator::new();
    let tab = layout.tabs[0].id.clone();
    for i in 0..40 {
        let target = file_target(&format!("程序 {i}"), &format!(r"C:\Apps\App{i}pp.exe"));
        layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids)
            .expect("加入分页不应失败");
    }
    layout
}

/// 几条不在任何分页里的库条目，只会在搜索或添加窗口里出现
pub(super) fn sample_scan() -> Vec<ScannedTarget> {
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

pub(super) fn build_panel(
    dir: &Path,
    layout: &Layout,
    settings: &Settings,
    scan: &[ScannedTarget],
) -> (App, PanelWindows, Arc<FakePlatform>) {
    build_panel_with_autostart(dir, layout, settings, scan, false)
}

/// 同 [`build_panel`]，`autostart` 指定假平台里 HKCU Run 值是否存在（`build_panel` 固定传 false）。
pub(super) fn build_panel_with_autostart(
    dir: &Path,
    layout: &Layout,
    settings: &Settings,
    scan: &[ScannedTarget],
    autostart: bool,
) -> (App, PanelWindows, Arc<FakePlatform>) {
    storage::save_layout(dir, layout).expect("写布局不应失败");
    storage::save_settings(dir, settings).expect("写设置不应失败");

    let platform = Arc::new(FakePlatform::new(FakeState {
        dirs: Some(DataDirs {
            config: dir.to_path_buf(),
            local: dir.to_path_buf(),
            logs: dir.to_path_buf(),
        }),
        autostart,
        ..FakeState::default()
    }));
    // 把上一个面板留下的记录清掉：先取走再建，这次创建的就全是本面板的
    WINDOWS.with(|cell| cell.borrow_mut().clear());
    let app = App::new().expect("创建面板不应失败");
    attach(
        &app,
        Arc::clone(&platform) as Arc<dyn icondock_core::platform::Platform>,
        PopupCounter::shared(),
        JsonGeometryStore::new(dir),
    )
    .expect("接线不应失败");

    // 建窗顺序固定：App::new 建主面板，attach 里再依次建添加、属性窗口
    let windows = WINDOWS.with(|cell| cell.borrow_mut().split_off(0));
    let mut windows = windows.into_iter();
    let mut take = |which: &str| {
        windows
            .next()
            .unwrap_or_else(|| panic!("创建面板时应当已建好{which}的窗口"))
    };
    let panel_windows = PanelWindows {
        main: take("主面板"),
        add: take("添加窗口"),
        props: take("属性窗口"),
    };

    super::dispatch(|st| st.apply_scan(scan.to_vec()));
    fill_icons(&[]);
    (app, panel_windows, platform)
}

pub(super) fn wait_for_launch(platform: &FakePlatform) -> LaunchRequest {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(request) = platform.with_state(|st| st.launches.last().cloned()) {
            return request;
        }
        assert!(Instant::now() < deadline, "没有等到启动请求");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 手动把图标填进缓存并刷新界面，`skip` 命中的标识故意留空看占位。
/// 网格、搜索结果、添加窗口三处都得填（缓存键带各自的图标变体），只出现在添加窗口的条目才收得到。
pub(super) fn fill_icons(skip: &[&str]) {
    fill_icons_with(skip, |_, size, i| Some(rounded_icon(size, i)));
}

/// `make_icon` 入参：条目标识、逻辑尺寸、在待填清单里的序号；返回 `None` 表示这条不填
pub(super) fn fill_icons_with(
    skip: &[&str],
    make_icon: impl Fn(&str, u32, usize) -> Option<RgbaIcon>,
) {
    super::dispatch(|st| {
        let size = st.phys_icon_size();
        // 动作类系统工具画矢量图标，填了假图标会盖住矢量分支，跳过
        // 必须先按格子位置排序再编号：`identity_cells` 是哈希表迭代顺序随机，
        // 而假图标颜色按序号 `i` 分配，不排序同一份代码两次出图颜色都不一样
        let mut grid_keys: Vec<((usize, usize), (IconKey, String))> = st
            .identity_cells
            .iter()
            .filter(|(identity, _)| {
                !st.library.iter().any(|item| {
                    item.target.identity_key() == **identity
                        && matches!(
                            item.target,
                            Target::System { ref tool } if tool.is_action_only()
                        )
                })
            })
            .map(|(identity, cells)| {
                (
                    cells.first().copied().unwrap_or((usize::MAX, usize::MAX)),
                    (
                        IconKey::new(identity.clone(), size, ""),
                        identity.to_owned(),
                    ),
                )
            })
            .collect();
        grid_keys.sort_by_key(|(pos, _)| *pos);
        let mut keys: Vec<(IconKey, String)> = grid_keys.into_iter().map(|(_, kv)| kv).collect();
        for &lib in &st.hits_library_index {
            if let Some(item) = st.library.get(lib) {
                if matches!(
                    item.target,
                    Target::System { ref tool } if tool.is_action_only()
                ) {
                    continue;
                }
                let identity = item.target.identity_key();
                keys.push((super::icons::icon_key_for(&item.target, size), identity));
            }
        }
        for &lib in &st.add_shown {
            if let Some(item) = st.library.get(lib) {
                if matches!(
                    item.target,
                    Target::System { ref tool } if tool.is_action_only()
                ) {
                    continue;
                }
                let identity = item.target.identity_key();
                keys.push((super::icons::icon_key_for(&item.target, size), identity));
            }
        }

        let mut images = Vec::new();
        for (i, (key, identity)) in keys.iter().enumerate() {
            if skip.iter().any(|frag| identity.contains(frag)) {
                continue;
            }
            if let Some(icon) = make_icon(identity, size, i) {
                images.push((key.clone(), super::to_image(&icon)));
            }
        }
        for (key, image) in images {
            st.icon_cache.insert(key.clone(), image.clone());
            st.spread_icon(&key.identity, image);
        }
        st.refresh_rows();
    });
}

/// 切分页会重新触发图标提取，而后台结果回不来，切完必须补填一次假图标
pub(super) fn select_tab(app: &App, index: i32, skip: &[&str]) {
    app.invoke_tab_selected(index);
    fill_icons(skip);
}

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
    let (left, top) = (inset + radius, inset + radius);
    let (right, bottom) = (size - inset - radius, size - inset - radius);

    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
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

/// 显示内存窗口、设尺寸并画稳。不设尺寸默认是 0x0，什么都画不出，弹窗也会按 0x0 摆位。
/// 只能设窗口自己的默认尺寸：没有事件循环，改过尺寸后重画会让边框圆角新旧混在一起，图不可信。
pub(super) fn show_window(window: &MinimalSoftwareWindow, width: u32, height: u32) {
    window.show().expect("在内存窗口上显示不应失败");
    window.set_size(PhysicalSize::new(width, height));
    draw_stable(window, "显示", width, height);
}

/// 连画三遍取最后一遍：第一遍触发尺寸回调和布局，配合拨时钟让过渡动画走完才稳定
pub(super) fn draw_stable(
    window: &MinimalSoftwareWindow,
    name: &str,
    width: u32,
    height: u32,
) -> SharedPixelBuffer<PremultipliedRgbaColor> {
    let mut shot = None;
    for _ in 0..3 {
        advance_clock();
        window.request_redraw();
        let mut buffer = SharedPixelBuffer::<PremultipliedRgbaColor>::new(width, height);
        let drawn = window.draw_if_needed(|renderer| {
            renderer.render(buffer.make_mut_slice(), width as usize);
        });
        assert!(drawn, "{name}：没有画出任何东西");
        shot = Some(buffer);
    }
    shot.expect("至少画了一遍")
}

/// 各窗口的默认尺寸，与界面文件里根组件的 width / height 一致
pub(super) const PANEL_WIDTH: u32 = 720;
pub(super) const PANEL_HEIGHT: u32 = 520;
pub(super) const ADD_WIDTH: u32 = 580;
pub(super) const ADD_HEIGHT: u32 = 540;
pub(super) const PROPS_WIDTH: u32 = 480;
pub(super) const PROPS_HEIGHT: u32 = 396;

/// 主面板默认尺寸的快照，等价于 `snapshot(..., PANEL_WIDTH, PANEL_HEIGHT)`
pub(super) fn panel_shot(
    window: &MinimalSoftwareWindow,
    name: &str,
    light: bool,
) -> SharedPixelBuffer<Rgb8Pixel> {
    snapshot(window, name, light, PANEL_WIDTH, PANEL_HEIGHT)
}

pub(super) fn snapshot(
    window: &MinimalSoftwareWindow,
    name: &str,
    light: bool,
    width: u32,
    height: u32,
) -> SharedPixelBuffer<Rgb8Pixel> {
    let shot = draw_stable(window, name, width, height);
    let composed = composite(&shot, if light { MICA_LIGHT } else { MICA_DARK });

    let path = snapshot_dir().join(format!("{name}.png"));
    let mut bytes = Vec::with_capacity((composed.width() * composed.height() * 3) as usize);
    for pixel in composed.as_slice() {
        bytes.extend_from_slice(&[pixel.r, pixel.g, pixel.b]);
    }
    write_png(
        &path,
        (composed.width(), composed.height(), &bytes),
        png::ColorType::Rgb,
        // png 0.17 不设置压缩档时的真实默认是 Fast（Info::default 为向后兼容固定它），
        // 显式写出来防止哪天依赖悄悄变了
        png::Compression::Fast,
        png::AdaptiveFilterType::NonAdaptive,
    );
    eprintln!("[快照] {name} {width}x{height} → {}", path.display());
    composed
}

/// 合成图四周留的边距，垫一圈模拟桌面色让圆角和边框看得出来
const MARGIN: u32 = 24;
const DESKTOP: [u8; 3] = [0x5a, 0x7d, 0x9a];
const MICA_DARK: [u8; 3] = [0x2b, 0x2b, 0x2b];
const MICA_LIGHT: [u8; 3] = [0xe4, 0xe4, 0xe4];

/// 把透明画布合成到 Mica 近似底色（真实 Mica 随壁纸变，这里只取大致亮度）和桌面色上。
/// 不能直接拿不透明画布渲染，否则半透明色会压在黑色上导致整体偏暗。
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

/// 写 PNG 共用出口：快照求快用 Fast/NonAdaptive，文档图进仓库求小体积用最高压缩加自适应过滤
pub(super) fn write_png(
    path: &Path,
    (width, height, bytes): (u32, u32, &[u8]),
    color: png::ColorType,
    compression: png::Compression,
    adaptive: png::AdaptiveFilterType,
) {
    let file = std::fs::File::create(path).expect("建图片文件不应失败");
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(compression);
    encoder.set_adaptive_filter(adaptive);
    let mut writer = encoder.write_header().expect("写 PNG 头不应失败");
    writer.write_image_data(bytes).expect("写 PNG 数据不应失败");
}

/// 取面板坐标 (x, y) 处的像素（函数内部自己加 `MARGIN` 边距）
pub(super) fn pixel_at(buffer: &SharedPixelBuffer<Rgb8Pixel>, x: u32, y: u32) -> Rgb8Pixel {
    buffer.as_slice()[((y + MARGIN) * buffer.width() + x + MARGIN) as usize]
}

/// 数面板坐标矩形 (x0..x1, y0..y1) 里满足条件的像素数（坐标不含边距）
pub(super) fn count_pixels(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    is: impl Fn(Rgb8Pixel) -> bool,
) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if is(pixel_at(buffer, x, y)) {
                n += 1;
            }
        }
    }
    n
}

fn hex_rgb(hex: &str) -> [u8; 3] {
    [1, 3, 5].map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("主题表里的色值是 #RRGGBB"))
}

fn luma(rgb: [u8; 3]) -> f32 {
    0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32
}

/// 强调色像素判据：设置气泡里只有勾选框、打开的开关与色卡点用它，数它能分清停在哪页
pub(super) fn is_accent(p: Rgb8Pixel) -> bool {
    let (r, g, b) = (p.r as i32, p.g as i32, p.b as i32);
    b > r + 60 && b > g + 20
}

/// 数色块内部亮度偏向 on-primary 一侧（与强调色中点比较）的像素。色块上的勾号/圆点用 on-primary，
/// 画错颜色就接近 0；区域必须框在色块内部，框外气泡底的亮度也会落进某一侧，数进来就失灵了。
fn count_toward_ink(
    shot: &SharedPixelBuffer<Rgb8Pixel>,
    tokens: &icondock_core::model::ThemeTokens,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> usize {
    let (accent, ink) = (
        luma(hex_rgb(tokens.accent)),
        luma(hex_rgb(tokens.on_primary)),
    );
    let mid = (accent + ink) / 2.0;
    count_pixels(shot, x0, y0, x1, y1, |p| {
        (luma([p.r, p.g, p.b]) < mid) == (ink < accent)
    })
}

/// 数蓝块范围内的纯白像素，用来区分带白圆点的开关/勾号和纯蓝实心色卡圆点。
/// 开关圆点靠右、右边只剩 2px 蓝轨，所以按「同一行蓝像素最小到最大 x 之间」判，不要求两侧夹蓝。
fn count_white_in_accent(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> usize {
    let is_white = |p: Rgb8Pixel| p.r >= 250 && p.g >= 250 && p.b >= 250;
    let mut n = 0;
    for y in y0..y1 {
        let xs: Vec<u32> = (x0..x1)
            .filter(|&x| is_accent(pixel_at(buffer, x, y)))
            .collect();
        let Some(&first) = xs.first() else { continue };
        let last = xs[xs.len() - 1];
        n += (first..=last)
            .filter(|&x| is_white(pixel_at(buffer, x, y)))
            .count();
    }
    n
}

/// 数选中芯片的中性半透明填充像素：与面板底参考点 (360, 480) 差 26..60 亮度级、且接近灰色的像素。
/// 未选中芯片、悬停、文字和彩色图标都落在这个窗口之外。
fn count_active_tab_fill(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
) -> usize {
    let base = pixel_at(buffer, 360, 480);
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = pixel_at(buffer, x, y);
            let grey = i32::from(p.r) - i32::from(p.g) <= 5
                && i32::from(p.g) - i32::from(p.b) <= 5
                && i32::from(p.g) - i32::from(p.r) <= 5
                && i32::from(p.b) - i32::from(p.g) <= 5;
            let shift = i32::from(p.r) - i32::from(base.r);
            if grey && shift.abs() >= 26 && shift.abs() <= 60 {
                count += 1;
            }
        }
    }
    count
}

/// 确认当前标签芯片在顶部标签栏一带（不限哪个标签，数整行）
fn assert_tab_bar_on_top(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let width = buffer.width() - 2 * MARGIN;
    let in_bar = count_active_tab_fill(buffer, 0, width, 6, 46);
    assert!(
        in_bar > 300,
        "顶部标签栏里应当有当前标签的填充底，实际只有 {in_bar} 个像素"
    );
}

/// 标签栏只写尺寸不写 y 会被摆到面板正中。只能在面板中部确实没条目的场景查，
/// 否则第三行条目的抗锯齿像素会落进亮度带冒充标签栏。
fn assert_no_tab_bar_in_middle(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let mid = count_active_tab_fill(buffer, 200, 700, 244, 276);
    assert!(
        mid < 20,
        "面板中部不该出现标签栏（只写尺寸不写坐标会被摆到正中间），实际有 {mid} 个像素"
    );
}

/// 确认当前标签芯片在左侧标签栏（x 12 到 120）；防居中由顶部场景的断言覆盖，布局代码共用。
fn assert_tab_bar_on_left(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let height = buffer.height() - 2 * MARGIN;
    let in_bar = count_active_tab_fill(buffer, 10, 122, 0, height);
    assert!(
        in_bar > 300,
        "左侧标签栏里应当有当前标签的填充底，实际只有 {in_bar} 个像素"
    );
}

/// 在闭包期间保活临时目录跑一个面板场景
fn with_sample_panel(layout: &Layout, settings: &Settings, body: impl FnOnce(&App, &PanelWindows)) {
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(dir.path(), layout, settings, &sample_scan());
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    body(&app, &windows);
}

#[test]
fn render_panel_snapshots() {
    install_platform();

    // 场景一：显式深色（默认跟随系统时快照平台报浅色偏好）。"浏览器"故意不给图标看占位与失效角标
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        },
        |app, windows| {
            let shot = panel_shot(&windows.main, "01-system-tab-top-64", false);
            assert_tab_bar_on_top(&shot);
            assert_no_tab_bar_in_middle(&shot);
            select_tab(app, 1, &["cmd.exe", "gone"]);
            let shot = panel_shot(&windows.main, "02-user-tab-top-64", false);
            // 只量芯片顶部 y 8..16 无文字区：文字抗锯齿边缘亮度也落在填充判定带里，会冒充残留填充
            assert!(
                count_active_tab_fill(&shot, 0, 120, 8, 16) < 20,
                "切走之后，第一个标签上不该还留着当前页的填充底"
            );
            assert!(
                count_active_tab_fill(&shot, 126, 238, 8, 16) > 300,
                "切过去之后，第二个标签上应当有当前页的填充底"
            );
            assert_tab_bar_on_top(&shot);
            select_tab(app, 2, &["gone"]);
            panel_shot(&windows.main, "03-small-tab-top-64", false);

            app.set_search_query("wx".into());
            app.invoke_search_query_changed("wx".into());
            fill_icons(&["wechat old"]);
            let hits = app.get_search_hits().row_count();
            assert!(hits >= 3, "搜索 wx 应当命中多条，实际 {hits} 条");
            panel_shot(&windows.main, "04-search-overlay", false);
        },
    );

    // 场景二：左侧标签栏，图标 96
    with_sample_panel(
        &sample_layout(TabBarPos::Left, 96),
        &Settings {
            icon_size: 96,
            tab_bar: TabBarPos::Left,
            ..Settings::default()
        },
        |app, windows| {
            select_tab(app, 1, &[]);
            let shot = panel_shot(&windows.main, "05-user-tab-left-96", false);
            assert_tab_bar_on_left(&shot);
        },
    );

    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: Theme::Light,
            ..Settings::default()
        },
        |app, windows| {
            select_tab(app, 1, &["gone"]);
            panel_shot(&windows.main, "06-user-tab-light", true);

            app.set_search_query("wx".into());
            app.invoke_search_query_changed("wx".into());
            fill_icons(&[]);
            panel_shot(&windows.main, "07-search-light", true);
        },
    );

    // 场景三B：跟随系统时快照平台的假系统偏好是浅色，所以渲染为浅色
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        |_, windows| {
            let shot = panel_shot(&windows.main, "14-default-system-light", true);
            assert_tab_bar_on_top(&shot);
            assert_no_tab_bar_in_middle(&shot);
        },
    );

    // 场景三C：浅色设置气泡
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: Theme::Light,
            ..Settings::default()
        },
        |app, windows| {
            app.invoke_open_settings();
            app.set_settings_theme(0);
            app.set_settings_autostart(true);
            app.set_settings_hide_icons(false);
            advance_clock();
            let shot = panel_shot(&windows.main, "15-settings-light", true);
            // 气泡在面板坐标 x 376..712、y 60..436：(536,88) 在标题与关闭按钮之间的空白，(100,460) 在气泡外
            let in_pop = pixel_at(&shot, 536, 88);
            assert!(
                in_pop.r >= 252 && in_pop.g >= 252 && in_pop.b >= 252,
                "设置气泡的卡片底应当出现在右上角，实际 ({},{},{})",
                in_pop.r,
                in_pop.g,
                in_pop.b
            );
            let below = pixel_at(&shot, 100, 460);
            assert!(
                below.r < 250,
                "设置气泡只是右上角的小卡片，左下方应当还是面板底，实际 ({},{},{})",
                below.r,
                below.g,
                below.b
            );
            // 各页叠在同一位置，靠蓝像素与蓝内白点数分辨：主题页无蓝、配色页只有蓝点无白心、通用页开关蓝底白点
            let accent = |shot: &SharedPixelBuffer<Rgb8Pixel>| {
                count_pixels(shot, 376, 60, 712, 436, is_accent)
            };
            let theme_page = accent(&shot);
            assert!(
                theme_page < 20,
                "主题页不该有蓝，实际 {theme_page} 个蓝像素"
            );
            app.set_settings_page(1);
            let palette = panel_shot(&windows.main, "17-settings-palette-light", true);
            let palette_accent = accent(&palette);
            let palette_white = count_white_in_accent(&palette, 376, 60, 712, 436);
            assert!(
            palette_accent >= 20 && palette_white == 0,
            "配色页有蓝色强调点但没有蓝底白点（那是开关和勾选框），实际 {palette_accent} 蓝、{palette_white} 白",
        );
            app.set_settings_page(2);
            let general = panel_shot(&windows.main, "18-settings-general-light", true);
            let general_accent = accent(&general);
            // 配色页的蓝像素数（三百多）跟一个开关（约五百）太接近，单靠蓝数分不清，得看蓝底白点
            let general_white = count_white_in_accent(&general, 376, 60, 712, 436);
            assert!(
                (800..1500).contains(&general_accent) && general_white >= 400,
                "通用页应当有两个打开的开关，实际 {general_accent} 蓝、{general_white} 蓝底白点"
            );
            // 托盘图标在第二行：轨道在面板坐标 x 660..697、y 246..267，默认开着
            let tray_switch = count_pixels(&general, 650, 236, 706, 276, is_accent);
            assert!(
                tray_switch >= 450,
                "通用页第二行应当是打开的托盘图标开关，实际 {tray_switch} 个蓝像素"
            );
            app.invoke_settings_tray_icon_changed(false);
            advance_clock();
            let tray_off = panel_shot(&windows.main, "18b-settings-general-tray-off-light", true);
            let off_switch = count_pixels(&tray_off, 650, 236, 706, 276, is_accent);
            assert_eq!(off_switch, 0, "关掉托盘图标后第二行的开关不该再有蓝");
            let autostart_switch = count_pixels(&tray_off, 650, 170, 706, 212, is_accent);
            assert!(
                autostart_switch >= 450,
                "关掉托盘图标不该影响开机自启的开关，实际 {autostart_switch} 个蓝像素"
            );
        },
    );

    // 场景三D：紫丁香家族深色，确认换家族后查表出图正常
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: Theme::Dark,
            color_family: ColorFamily::Purple,
            ..Settings::default()
        },
        |_, windows| {
            panel_shot(&windows.main, "16-purple-family-dark", false);
        },
    );

    // 场景三E：八套参考站配色只有本色一组，面板底必须逐像素等于原站第一色，且浅/深主题切换完全不变色
    for (family, mica_light, name, background) in [
        (
            ColorFamily::Sweden,
            true,
            "20-sweden-site",
            [0xf5, 0xf5, 0xf5],
        ),
        (
            ColorFamily::NavyBlush,
            true,
            "21-navy-blush-site",
            [0xf2, 0xf2, 0xf2],
        ),
        (
            ColorFamily::Turquoise,
            true,
            "22-turquoise-site",
            [0xe0, 0xf2, 0xf1],
        ),
        (
            ColorFamily::Autumn,
            true,
            "23-autumn-site",
            [0xf7, 0xe1, 0xb8],
        ),
        (
            ColorFamily::Cyberpunk,
            false,
            "24-cyberpunk-site",
            [0x0f, 0x0f, 0x0f],
        ),
        (
            ColorFamily::HackerNews,
            false,
            "25-hacker-news-site",
            [0x1d, 0x1f, 0x21],
        ),
        (
            ColorFamily::Sapphire,
            false,
            "26-sapphire-site",
            [0x0f, 0x1c, 0x2e],
        ),
        (
            ColorFamily::Lavender,
            false,
            "27-lavender-site",
            [0x3b, 0x2d, 0x4d],
        ),
    ] {
        let build = |theme: Theme| {
            let dir = tempfile::tempdir().expect("建临时目录不应失败");
            let settings = Settings {
                theme,
                color_family: family,
                ..Settings::default()
            };
            let built = build_panel(
                dir.path(),
                &sample_layout(TabBarPos::Top, 64),
                &settings,
                &sample_scan(),
            );
            (dir, built)
        };
        let (_kept, (app, windows, _)) = build(Theme::Light);
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        let under_light = panel_shot(&windows.main, name, mica_light);
        let at = pixel_at(&under_light, 100, 460);
        assert_eq!(
            [at.r, at.g, at.b],
            background,
            "{name} 的面板底应当逐像素是原站的第一个色值"
        );
        // on-primary 偏深（亮色轨道配深圆点）的家族，额外验证开关圆点确实用 on-primary 画
        let tokens = icondock_core::model::theme_tokens(family, true);
        if luma(hex_rgb(tokens.on_primary)) < 128.0 {
            app.invoke_open_settings();
            app.set_settings_page(2);
            advance_clock();
            let general = panel_shot(&windows.main, &format!("{name}-general"), mica_light);
            // 只框右侧圆点内部 (677,184)..(693,200)，避开纯强调色轨道和气泡底
            let dot = count_toward_ink(&general, &tokens, 677, 184, 693, 200);
            assert!(
                dot >= 200,
                "{name}：开关的圆点应当是深色，实际 {dot} 个像素"
            );
        }
        drop((app, windows));
        // 换深色主题再画一张，面板内部 (8..W-8, 8..H-8) 必须逐像素不变（边缘外是模拟桌面，不比）
        let (_kept, (_app, windows, _)) = build(Theme::Dark);
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        let under_dark = composite(
            &draw_stable(&windows.main, name, PANEL_WIDTH, PANEL_HEIGHT),
            if mica_light { MICA_LIGHT } else { MICA_DARK },
        );
        for y in 8..PANEL_HEIGHT - 8 {
            for x in 8..PANEL_WIDTH - 8 {
                assert_eq!(
                    pixel_at(&under_light, x, y),
                    pixel_at(&under_dark, x, y),
                    "{name}：主题从浅切到深，面板 ({x},{y}) 处的像素变了"
                );
            }
        }
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout_many(TabBarPos::Top, 64),
            &Settings::default(),
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        select_tab(&app, 1, &[]);
        let shot = panel_shot(&windows.main, "12-grid-scrolls", false);
        assert_grid_first_row_intact(&shot);
    }

    // 场景五：条目右键菜单（菜单底断言用深色值，所以显式深色主题）
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        },
        |app, windows| {
            // 用户条目菜单才有「始终以管理员身份运行」项；先给它打上管理员标记，菜单里才会画勾号
            select_tab(app, 1, &[]);
            fill_icons(&[]);
            super::dispatch(|st| {
                let entry_id = st.layout.tabs[0].entries[0].clone();
                let mut display = super::find_target(&st.layout, &entry_id)
                    .and_then(|t| t.display().cloned())
                    .expect("样例的第一个条目应当有显示设置");
                display.run_as_admin = true;
                let target_id = st
                    .layout
                    .entries
                    .get(&entry_id)
                    .map(|e| e.target.clone())
                    .expect("样例的第一个条目应当指向一个目标");
                super::actions::update_display(&mut st.layout, &target_id, display)
                    .expect("写回管理员标记不应失败");
            });
            let pos = slint::LogicalPosition::new(
                super::grid::GRID_PAD + 32.0,
                super::grid::TAB_BAR_H + super::grid::GRID_PAD + 32.0,
            );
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
            let shot = panel_shot(&windows.main, "13-context-menu", false);
            assert_context_menu_at(&shot);
            // 快照不渲染字体字形，勾号必须用 Path 画才数得到强调色像素；坐标取自 pngdiff 差异包围盒
            let hook = count_pixels(&shot, 60, 168, 84, 190, is_accent);
            assert!(
                hook >= 12,
                "菜单勾号应当是路径画的强调色勾，实际 {hook} 个强调色像素"
            );
            assert!(
                is_accent(pixel_at(&shot, 73, 177)),
                "菜单勾号笔画上 (73,177) 应当是强调色，实际 {:?}",
                pixel_at(&shot, 73, 177)
            );
        },
    );

    // 场景五之二：空白右键菜单（含退出项，深色主题）
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        },
        |_, windows| {
            fill_icons(&[]);
            let pos = slint::LogicalPosition::new(100.0, 400.0);
            let button = slint::platform::PointerEventButton::Right;
            for pressed in [true, false] {
                let event = if pressed {
                    slint::platform::WindowEvent::PointerPressed {
                        position: pos,
                        button,
                    }
                } else {
                    slint::platform::WindowEvent::PointerReleased {
                        position: pos,
                        button,
                    }
                };
                windows.main.dispatch_event(event);
            }
            let shot = panel_shot(&windows.main, "13-blank-context-menu", false);
            assert_blank_menu_at(&shot);
        },
    );

    // 场景六：关机确认框居中（边线断言是深色值，显式深色主题）
    with_sample_panel(
        &sample_layout(TabBarPos::Top, 64),
        &Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        },
        |app, windows| {
            app.invoke_entry_activated(
                system_entry_id(icondock_core::model::SystemTool::Shutdown).into(),
            );
            let shot = panel_shot(&windows.main, "08-confirm-dialog", false);
            assert_dialog_centered(&shot);
        },
    );

    for (name, light) in [("09-add-window", false), ("10-add-window-light", true)] {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = if light {
            Settings {
                theme: Theme::Light,
                ..Settings::default()
            }
        } else {
            Settings {
                theme: Theme::Dark,
                ..Settings::default()
            }
        };
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        // 第一条还没加入任何分页的条目：它只在添加窗口里出现，图标要靠分发才能到
        let fresh = super::dispatch(|st| {
            st.open_add_window();
            st.add_view.selected = [2usize, 5].into_iter().collect();
            st.refresh_add_rows();
            st.add_shown
                .iter()
                .position(|&lib| st.library.get(lib).is_some_and(|item| !item.in_tabs))
        })
        .flatten()
        .expect("样例应用库里应当有还没加入分页的条目");
        fill_icons(&[]);
        show_window(&windows.add, ADD_WIDTH, ADD_HEIGHT);
        let shot = snapshot(&windows.add, name, light, ADD_WIDTH, ADD_HEIGHT);
        // 主题对象每个窗口各有一份，独立窗口要单独设置过才对得上主题
        assert_window_chrome(&shot, light, ADD_WIDTH);
        assert_add_icons(&shot, fresh);
        // 行末选中勾号也是 Path 画的强调色，探针取自 pngdiff 差异包围盒（笔画点 (546,196)）
        let hook = count_pixels(&shot, 540, 190, 552, 204, is_accent);
        assert!(
            hook >= 12,
            "选中条目行末端应当有路径画的勾号，实际 {hook} 个强调色像素"
        );
        assert!(
            is_accent(pixel_at(&shot, 546, 196)),
            "勾号笔画上 (546,196) 应当是强调色，实际 {:?}",
            pixel_at(&shot, 546, 196)
        );
    }

    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: Theme::Light,
            ..Settings::default()
        };
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        super::dispatch(|st| {
            let props = &st.props;
            props.set_entry_name("Visual Studio Code".into());
            props.set_type_name("文件".into());
            props.set_name("Visual Studio Code".into());
            props.set_path(r"C:\Apps\VSCode\Code.exe".into());
            props.set_args("--disable-gpu".into());
            props.set_working_dir(r"C:\Apps\VSCode".into());
            props.set_path_editable(true);
            props.set_admin_editable(true);
            props.set_run_as_admin(false);
        });
        show_window(&windows.props, PROPS_WIDTH, PROPS_HEIGHT);
        let shot = snapshot(
            &windows.props,
            "11-props-window-light",
            true,
            PROPS_WIDTH,
            PROPS_HEIGHT,
        );
        assert_window_chrome(&shot, true, PROPS_WIDTH);
    }
}

/// 网格要滚动时第一行仍在标签栏下方：手算坐标的容器漏写 y 会被摆到正中间，第一行上移钻进标签栏底下
fn assert_grid_first_row_intact(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let pad = super::grid::GRID_PAD as u32;
    let top = super::grid::TAB_BAR_H as u32;
    let saturation = |y: u32| {
        let x = pad + 32;
        let p = pixel_at(buffer, x, y);
        p.r.max(p.g).max(p.b) - p.r.min(p.g).min(p.b)
    };
    assert!(
        saturation(top + pad + 32) > 40,
        "网格要滚动时，第一行的第一个图标格中心应当是图标色块：第一行被整体上移了"
    );
    assert!(
        saturation(top + pad / 2) < 12,
        "标签栏与第一行之间的留白里不该有图标：第一行被整体上移了"
    );
}

/// 右键菜单外框左上角必须落在鼠标按下点（相对内容区算坐标），尺寸要显式写，否则弹不出或跑偏
fn assert_context_menu_at(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let (left, top) = (52u32, 52 + super::grid::TAB_BAR_H as u32);
    let near = |x: u32, y: u32, want: [u8; 3], what: &str| {
        let p = pixel_at(buffer, x, y);
        assert!(
            p.r.abs_diff(want[0]) <= 3 && p.g.abs_diff(want[1]) <= 3 && p.b.abs_diff(want[2]) <= 3,
            "({x},{y}) 处应当是{what}，实际 ({},{},{})",
            p.r,
            p.g,
            p.b
        );
    };
    // 取样避开文字与鼠标所在的左上高亮行
    const MENU: [u8; 3] = [0x3a, 0x3a, 0x3c];
    near(left + 100, top + 110, MENU, "右键菜单的底");
    near(left + 188, top + 110, MENU, "右键菜单的底");
    let is_panel = |x: u32, y: u32, what: &str| {
        let p = pixel_at(buffer, x, y);
        assert!(
            (36..44).contains(&p.r),
            "{what}（{x},{y}）应当是面板底，实际 ({},{},{})",
            p.r,
            p.g,
            p.b
        );
    };
    is_panel(left + 202, top + 4, "菜单右缘之外");
    // 十行加两条分隔线，上下各留 4：菜单高 278
    is_panel(left + 100, top + 284, "菜单下缘之外");
}

/// 空白右键菜单左缘对准右键 x，末尾保留分隔线与退出项（托盘图标关掉后这是唯一退出入口）。
/// 右键按在 (100, 400)，菜单高 129 贴底落在 x 100..295、y 391..519，分隔线在 y 483。
fn assert_blank_menu_at(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let near = |x: u32, y: u32, want: [u8; 3], what: &str| {
        let p = pixel_at(buffer, x, y);
        assert!(
            p.r.abs_diff(want[0]) <= 3 && p.g.abs_diff(want[1]) <= 3 && p.b.abs_diff(want[2]) <= 3,
            "({x},{y}) 处应当是{what}，实际 ({},{},{})",
            p.r,
            p.g,
            p.b
        );
    };
    const MENU: [u8; 3] = [0x3a, 0x3a, 0x3c];
    const LINE: [u8; 3] = [0x51, 0x51, 0x55];
    near(100, 500, LINE, "空白菜单的左边框");
    near(295, 500, LINE, "空白菜单的右边框");
    near(270, 391, LINE, "空白菜单的上边框");
    near(270, 420, MENU, "空白菜单的底");
    near(270, 483, LINE, "退出 IconDock 上方的分隔线");
    near(270, 500, MENU, "退出 IconDock 那一行的底");
    near(270, 519, LINE, "空白菜单的下边框");
    // 面板底的亮度是 40：右缘之外应当回到它
    let outside = pixel_at(buffer, 300, 500);
    assert!(
        (36..44).contains(&outside.r),
        "菜单右缘之外 (300,500) 应当是面板底，实际 ({},{},{})",
        outside.r,
        outside.g,
        outside.b
    );
    let blue = count_pixels(buffer, 100, 391, 296, 520, is_accent);
    assert_eq!(blue, 0, "空白菜单里不该有强调色，实际 {blue} 个蓝像素");
}

/// 独立窗口底色跟上主题、标题条里有标题文字。标题条漏写 y 会被摆到窗口正中，独立窗口 Theme 没单独同步会显示错主题
fn assert_window_chrome(buffer: &SharedPixelBuffer<Rgb8Pixel>, light: bool, width: u32) {
    let bg = pixel_at(buffer, width / 2, 4);
    if light {
        assert!(
            bg.r >= 250 && bg.g >= 250 && bg.b >= 250,
            "浅色主题下独立窗口的底应当是白的，实际 ({},{},{})",
            bg.r,
            bg.g,
            bg.b
        );
    } else {
        assert!(
            (40..64).contains(&bg.r) && bg.r.abs_diff(bg.g) < 4,
            "深色主题下独立窗口的底应当是比面板亮一级的灰，实际 ({},{},{})",
            bg.r,
            bg.g,
            bg.b
        );
    }
    // 避开右端关闭按钮，只扫标题文字带
    let mut ink = 0;
    for y in 14..38 {
        for x in 24..width - 96 {
            let p = pixel_at(buffer, x, y);
            if p.r.abs_diff(bg.r) > 60 {
                ink += 1;
            }
        }
    }
    assert!(
        ink > 150,
        "独立窗口顶部的标题条里应当有标题文字，实际只有 {ink} 个像素与底色不同"
    );
}

/// 添加窗口第 `index` 条（筛选后序号）的图标中心，坐标按 add_window.slint 各区块高度推出
fn add_icon_center(index: usize) -> (u32, u32) {
    const PAD: u32 = 24;
    const LIST_TOP: u32 = 52 + PAD + 44 + 12 + 32 + 12;
    const ROW_STEP: u32 = 44 + 4;
    let cols = super::grid::ADD_ROW_CELLS as u32;
    let cell_w = (ADD_WIDTH - 2 * PAD - (cols - 1) * 4) / cols;
    let (col, row) = (index as u32 % cols, index as u32 / cols);
    (
        PAD + col * (cell_w + 4) + 8 + 14,
        LIST_TOP + row * ROW_STEP + 22,
    )
}

/// 没加入任何分页、只出现在添加窗口里的条目也必须收到图标
fn assert_add_icons(buffer: &SharedPixelBuffer<Rgb8Pixel>, fresh: usize) {
    for (what, index) in [("第一条", 0), ("第一条还没加入分页的", fresh)] {
        let (x, y) = add_icon_center(index);
        let p = pixel_at(buffer, x, y);
        let sat = p.r.max(p.g).max(p.b) - p.r.min(p.g).min(p.b);
        assert!(
            sat > 40,
            "添加窗口列表里{what}条目（第 {index} 条）的图标格 ({x},{y}) 应当是图标色块，实际 ({},{},{})",
            p.r,
            p.g,
            p.b
        );
    }
}

/// 看 360x200 确认框四条边的中点有没有边线（亮度约 75，区别于面板底 40 与卡片实底 50）来判断居中
fn assert_dialog_centered(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let (w, h) = (PANEL_WIDTH as i32, PANEL_HEIGHT as i32);
    let (dw, dh) = (360, 200);
    let left = (w - dw) / 2;
    let top = (h - dh) / 2;
    let is_line = |x: i32, y: i32| {
        let p = pixel_at(buffer, x as u32, y as u32);
        (68..84).contains(&p.r) && p.r.abs_diff(p.g) < 6 && p.g.abs_diff(p.b) < 6
    };
    assert!(is_line(w / 2, top), "确认框的上边应当在面板中部");
    assert!(is_line(w / 2, top + dh - 1), "确认框的下边应当在面板中部");
    assert!(is_line(left, h / 2), "确认框的左边应当在面板中部偏左");
    assert!(
        is_line(left + dw - 1, h / 2),
        "确认框的右边应当在面板中部偏右"
    );
    for (x, y) in [
        (w / 2, 12),
        (w / 2, h - 12),
        (12, h / 2),
        (w - 12, h / 2),
        (w / 2, top + 40),
        (left + 20, top + dh - 20),
    ] {
        assert!(
            !is_line(x, y),
            "({x},{y}) 处不该是确认框的边线：面板四边与卡片内部都没有细线"
        );
    }
}

/// 结果行的 `index` 必须是结果列表里的位置而非应用库下标，否则上下键高亮与回车启动对不上
#[test]
fn 搜索结果的序号是它在列表里的位置() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, platform) = build_panel(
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

/// 落点计算要把滚动区内容高度/行位置算全，漏掉行偏移会把第二行条目错算到第一行
#[test]
fn 拖动第二行的条目时落点按真实位置算() {
    use super::grid;
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(
        dir.path(),
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    select_tab(&app, 1, &[]);
    let cols = grid::grid_columns(PANEL_WIDTH as f32, 64);
    assert_eq!(cols, 8, "720 宽、64 像素档应当是 8 列，第二行才有 3 个条目");
    let order =
        || super::dispatch(|st| st.layout.tabs[0].entries.clone()).expect("界面状态应当还在");
    let before = order();
    assert_eq!(before.len(), 11, "样例的\"常用\"分页应当有 11 个条目");

    let (pad, gap, name_area, icon) = (grid::GRID_PAD, grid::GRID_SP, grid::CELL_NAME_AREA, 64.0);
    // 事件坐标相对窗口，内容区在标签栏下方要加上 TAB_BAR_H
    let y = grid::TAB_BAR_H + pad + icon + name_area + gap + icon / 2.0;
    let at = |col: f32| slint::LogicalPosition::new(pad + col * (icon + gap) + icon / 2.0, y);
    let left = slint::platform::PointerEventButton::Left;
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: at(0.0),
            button: left,
        });
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(at(0.0).x + 10.0, y),
        });
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at(2.0) });
    assert_eq!(
        app.get_drag_indicator_index(),
        (cols + 2) as i32,
        "拖到第二行第 2 格上时，插入位置指示线应当在下标 10 处"
    );
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: at(2.0),
            button: left,
        });

    let mut expected = before[..8].to_vec();
    expected.extend_from_slice(&before[9..]);
    expected.push(before[8].clone());
    assert_eq!(order(), expected, "原来在下标 8 的条目应当被挪到末尾");
}

/// 走完整 press/move/release 手势，验证重启图标落到第 0 格且 `drag-active` 与指示线复位。
/// 复位断言必须走真实手势才测得到：松手回调里 `entry-dropped` 重建行模型会释放发回调的格子，
/// 若复位写在它后面，经弱引用上溯根属性的赋值会被整条跳过，指示线和 drag-active 残留。
#[test]
fn 系统分页拖动后第0格显示重启的矢量图标() {
    use super::grid::{CELL_NAME_AREA, GRID_PAD, GRID_SP, TAB_BAR_H};
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, _) = build_panel(
        dir.path(),
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
    let before = panel_shot(&windows.main, "28-system-tab-before-tool-drag", false);
    // 第 0 格图标区域：图标 64px 从 (GRID_PAD, TAB_BAR_H + GRID_PAD) 起，
    // 探针取内缩后的中心区域 (28,80)..(76,128)，避开边缘抗锯齿与下方的名称文字
    let blue_before = count_pixels(&before, 28, 80, 76, 128, is_accent);
    assert_eq!(
        blue_before, 0,
        "拖动前第 0 格是\"此电脑\"的假图标色块，不该有强调蓝，实际 {blue_before} 个"
    );
    // 落在第 0 格的指示线：竖线 3 像素宽，画在第 0 格左边界上（x 12..15），高度到名称区上沿
    let indicator =
        |shot: &SharedPixelBuffer<Rgb8Pixel>| count_pixels(shot, 11, 76, 17, 144, is_accent);
    assert_eq!(indicator(&before), 0, "拖动前不该有指示线");

    let icon = 64.0f32;
    let step = icon + GRID_SP;
    let at = |col: f32, row: f32| {
        slint::LogicalPosition::new(
            GRID_PAD + col * step + icon / 2.0,
            TAB_BAR_H + GRID_PAD + row * (icon + CELL_NAME_AREA + GRID_SP) + icon / 2.0,
        )
    };
    let left = slint::platform::PointerEventButton::Left;
    let send = |event: slint::platform::WindowEvent| windows.main.dispatch_event(event);
    let start = at(0.0, 1.0);
    let target = at(0.0, 0.0);
    send(slint::platform::WindowEvent::PointerPressed {
        position: start,
        button: left,
    });
    send(slint::platform::WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(start.x + 10.0, start.y),
    });
    send(slint::platform::WindowEvent::PointerMoved { position: target });
    assert!(
        app.get_drag_active(),
        "拖着的时候 drag-active 应当为真，否则后面的复位断言什么也证明不了"
    );
    assert!(app.get_drag_indicator_visible(), "拖着的时候指示线应当可见");

    send(slint::platform::WindowEvent::PointerReleased {
        position: target,
        button: left,
    });

    let after = panel_shot(&windows.main, "29-system-tab-after-tool-drag", false);
    let blue_after = count_pixels(&after, 28, 80, 76, 128, is_accent);
    assert!(
        blue_after >= 30,
        "第 0 格应当显示\"重启\"的强调色矢量图标，实际 {blue_after} 个蓝像素"
    );
    // 笔画上的一个纯色点（圆环顶部横笔的中心，坐标由出图后按 PNG 实测）
    assert!(
        is_accent(pixel_at(&after, 52, 96)),
        "重启图标笔画上 (52,96) 应当是强调色，实际 {:?}",
        pixel_at(&after, 52, 96)
    );
    assert!(!app.get_drag_indicator_visible(), "松手后指示线应当撤掉");
    assert_eq!(indicator(&after), 0, "松手后面板上不该再留着指示线");
    assert!(
        !app.get_drag_active(),
        "松手后 drag-active 应当复位，否则下一次单击会被当成拖动放手"
    );
}

/// `cell.index` 是筛选后位置，点击时逻辑侧拿它查筛选结果；填成应用库下标会在筛选后点 A 加 B
#[test]
fn 添加窗口的序号是它在筛选结果里的位置() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, _) = build_panel(
        dir.path(),
        &sample_layout(TabBarPos::Top, 64),
        &Settings::default(),
        &sample_scan(),
    );
    // 筛网址类（在库里排在文件后面），保证应用库下标与筛选位置明显错开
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
