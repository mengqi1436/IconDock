//! 界面快照：不开真实窗口，在内存里把面板画成图片。
//!
//! 用来在不能弹窗的环境里（用户正在用电脑）检查布局、字体与配色。平台层只负责给每个
//! 组件一块可以画的区域，不创建任何系统窗口；数据用 [`FakePlatform`] 与临时目录安排。
//! 图片写到 `target/tmp/panel-snapshots/`，不进仓库。
//!
//! 这个进程里没有事件循环，后台线程回传的东西（扫描结果、图标）到不了主线程，
//! 所以扫描结果由这里直接交给状态，图标由这里直接填进缓存。
//!
//! 放进说明文档的那套截图（`docs/screenshots/`）由 [`super::doc_shots`] 用同一套基础出图。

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
    /// 本线程是否已经装过平台
    static PLATFORM_INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// 快照平台的时钟起点。把它往前拨，界面上的过渡动画就等于走完了
    static CLOCK_ORIGIN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// 一个面板连同它的两个附属窗口的内存窗口
pub(super) struct PanelWindows {
    pub(super) main: Rc<MinimalSoftwareWindow>,
    pub(super) add: Rc<MinimalSoftwareWindow>,
    pub(super) props: Rc<MinimalSoftwareWindow>,
}

/// 只负责"给组件一块可以画的区域"的平台，并记下创建过的窗口。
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

/// 建任何组件之前先调用这个。
///
/// Slint 把平台上下文按线程存放：`set_platform` 只对调用它的线程生效，别的线程里
/// 创建组件会落到真实的窗口后端上去。测试各自跑在独立线程里，所以每线程装一份。
pub(super) fn install_platform() {
    if PLATFORM_INSTALLED.with(|flag| flag.replace(true)) {
        return;
    }
    CLOCK_ORIGIN.with(|cell| cell.set(Some(Instant::now())));
    slint::platform::set_platform(Box::new(SnapshotPlatform)).expect("装快照平台不应失败");
}

/// 把快照平台的时钟往前拨两秒，再让 Slint 过一遍定时器与动画。
///
/// 这个环境没有事件循环，没人替我们推进时间：带过渡的属性会停在动画的第一帧
/// （比如切换分页后，选中底还留在上一个标签上）。拨过时钟再画，画的就是动画走完的样子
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

/// 系统里一定有的文件，拿来做样例。路径真实存在，条目才不会被当成失效。
/// test_support 的 12 项清单以它为前 9 项（单一来源）。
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

/// 样例布局的"常用"分页换成 40 个条目：64 像素档、720 宽时是 5 行，多到网格要滚动。
/// 条目少的分页看不出滚动区的容器有没有被居中（内容不超过视口时偏移恰好是 0）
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

/// 样例扫描结果：几条还没加入任何分页的应用库条目，搜索时才会出现。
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

/// 建一个带样例数据的面板。调用方用自己的临时目录守着 `dir`。
/// 返回的面板、三个内存窗口与假平台都归调用方，测试借假平台查看启动请求。
pub(super) fn build_panel(
    dir: &Path,
    layout: &Layout,
    settings: &Settings,
    scan: &[ScannedTarget],
) -> (App, PanelWindows, Arc<FakePlatform>) {
    build_panel_with_autostart(dir, layout, settings, scan, false)
}

/// 同 [`build_panel`]，但可指定假平台里真实的开机自启状态（即 HKCU Run 值是否存在）。
/// 默认 [`build_panel`] 用 false，对应 Run 值不存在。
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

    // 创建顺序：App::new 建主面板，attach 里依次建添加窗口与属性窗口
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

/// 等后台线程把启动请求记下来，最多等几秒。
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

/// 把图标直接填进缓存并刷新到界面上。`skip` 里的片段若出现在条目的标识里，
/// 这一条就不给图标，用来看占位的样子。
/// 网格、搜索结果、添加窗口三处的条目都要覆盖：图标到达后的分发看的是条目标识，
/// 但前提是缓存里有它那把钥匙（带各自的图标变体）
fn fill_icons(skip: &[&str]) {
    fill_icons_with(skip, |_, size, i| Some(rounded_icon(size, i)));
}

/// [`fill_icons`] 的通用形：图标由 `make_icon` 按条目标识给出，返回 `None` 表示这一条不给。
/// `size` 是图标的逻辑边长，`i` 是这一条在待填清单里的序号
pub(super) fn fill_icons_with(
    skip: &[&str],
    make_icon: impl Fn(&str, u32, usize) -> Option<RgbaIcon>,
) {
    super::dispatch(|st| {
        let size = st.phys_icon_size();
        // 网格里的条目，加上搜索结果里来自应用库的条目。
        // 动作类系统工具跳过：真实提取对它们返回空，界面画的是矢量图标，
        // 这里填了假图标就会把矢量分支盖住
        // 网格这批必须先按格子位置排好序再编号：identity_cells 是哈希表，
        // 迭代顺序每个进程都不同，而下面按清单序号调 make_icon、假图标的颜色
        // 跟着序号走，不排序的话快照连跑两次出的图都不一样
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
        // 添加窗口里在列的条目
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

/// 切到某个标签。切分页会重新发起图标提取，结果回不来，所以要补填。
pub(super) fn select_tab(app: &App, index: i32, skip: &[&str]) {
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

/// 把一个窗口显示出来、设成给定尺寸并画稳。
///
/// 内存窗口显示之后尺寸是 0x0，不设尺寸就什么都画不出来，弹出来的对话框也会按 0x0
/// 去摆位置。尺寸只能用窗口自己的默认尺寸：没有事件循环，从默认尺寸再变一次的话，
/// 窗口里的边框、圆角和内容会新旧尺寸混在一起，画出来的图不可信。
/// 面板缩小后的布局留给人工验证。
pub(super) fn show_window(window: &MinimalSoftwareWindow, width: u32, height: u32) {
    window.show().expect("在内存窗口上显示不应失败");
    window.set_size(PhysicalSize::new(width, height));
    draw_stable(window, "显示", width, height);
}

/// 画三遍并取后一遍：第一遍是为了触发布局与"宽度变了"的回调，第二遍之后过渡动画
/// 已经走完，第三遍才是稳定的画面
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

/// 画一张图存成 PNG，并把合成好的画面返回给调用方检查。
///
/// 渲染用的是带透明通道的画布，画完再合成到一层背景上。背景取 Mica 的大致亮度
/// （真实颜色随壁纸变化，这里只求观感接近），四周再留一圈桌面色，圆角和边框才看得出。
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

/// 写 PNG 的共用出口（快照与文档截图同用一份 encoder 样板）。
/// `bytes` 按 `color` 的每像素字节数展开；压缩档与自适应过滤由调用方按用途选：
/// 快照只求快（png 的默认压缩与逐行同一种过滤），进仓库的文档图求体积
/// （最高压缩加逐行自适应过滤，同样无损、体积减半）。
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

/// 一块区域里给定位置的那个像素（坐标是面板内的，不含边距）。
pub(super) fn pixel_at(buffer: &SharedPixelBuffer<Rgb8Pixel>, x: u32, y: u32) -> Rgb8Pixel {
    buffer.as_slice()[((y + MARGIN) * buffer.width() + x + MARGIN) as usize]
}

/// 一块区域里满足条件的像素数（坐标是面板内的，不含边距）。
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

/// `#RRGGBB` 转成三个通道
fn hex_rgb(hex: &str) -> [u8; 3] {
    [1, 3, 5].map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("主题表里的色值是 #RRGGBB"))
}

/// 亮度的近似值，用来判断一个像素落在两个颜色之间靠哪一侧
fn luma(rgb: [u8; 3]) -> f32 {
    0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32
}

/// 强调蓝。设置气泡里只有勾选框、打开的开关与色卡圆点是蓝的，
/// 数它就能分清气泡停在哪一页
fn is_accent(p: Rgb8Pixel) -> bool {
    let (r, g, b) = (p.r as i32, p.g as i32, p.b as i32);
    b > r + 60 && b > g + 20
}

/// 一块区域（面板坐标）里朝 on-primary 一侧的像素数：亮度落在强调色与 on-primary 的
/// 中点的哪一侧。强调色块上画着的勾号、圆点用的就是 on-primary，画错颜色时接近 0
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

/// 工具页第一个勾选框内部（面板坐标 x 396..413、y 195..212，去掉圆角边缘一圈）朝勾号色
/// 一侧的像素数。只看框内：框外的气泡底也朝着勾号色那一侧，数进来看不出勾号在不在
fn check_mark_pixels(
    shot: &SharedPixelBuffer<Rgb8Pixel>,
    tokens: &icondock_core::model::ThemeTokens,
) -> usize {
    count_toward_ink(shot, tokens, 397, 196, 413, 212)
}

/// 蓝块的包围盒里的纯白像素：开关的圆点、勾选框的勾号都画在蓝块里面；
/// 配色页的色点是实心蓝圆点，它的包围盒里没有白。数它把通用页一个开关
/// 工具页九个勾选框与配色页分开。圆点在开关右端，右边只剩两像素蓝轨，
/// 所以不按两侧夹蓝判，按落在蓝块范围里判
fn count_white_in_accent(
    buffer: &SharedPixelBuffer<Rgb8Pixel>,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> usize {
    let is_white = |p: Rgb8Pixel| p.r >= 250 && p.g >= 250 && p.b >= 250;
    // 每一行里蓝像素出现过的最小与最大 x；这一行两者之间的白像素就是蓝块里的白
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

/// 数一块区域里"选中芯片的填充底"像素。选中标签的表达是亮一级的中性填充加主色文字，
/// 没有描边；填充是半透明的，合成后与面板底差十几个亮度级。
/// 参考点取面板下缘（两处用到断言的场景那里都只有面板底），
/// 只数与它差 10 到 32 级、通道彼此接近的像素：未选中芯片（差约 8）、悬停、
/// 次要文字、占位灰与样例图标的色块都落在阈值之外。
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

/// 当前标签的芯片在顶部标签栏那一带（栏高 52，芯片上下各留 8）。
/// 当前是第几个标签不限，所以数的是整行。
fn assert_tab_bar_on_top(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let width = buffer.width() - 2 * MARGIN;
    let in_bar = count_active_tab_fill(buffer, 0, width, 6, 46);
    assert!(
        in_bar > 300,
        "顶部标签栏里应当有当前标签的填充底，实际只有 {in_bar} 个像素"
    );
}

/// 标签栏若丢失坐标，会被界面库摆到面板正中（y 234 到 286）。只在确实空白的场景查：
/// 条目多到第三行的分页里，条目边缘的抗锯齿像素会落进同一个亮度带，冒充标签栏。
fn assert_no_tab_bar_in_middle(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let mid = count_active_tab_fill(buffer, 200, 700, 244, 276);
    assert!(
        mid < 20,
        "面板中部不该出现标签栏（只写尺寸不写坐标会被摆到正中间），实际有 {mid} 个像素"
    );
}

/// 当前标签的芯片在左侧标签栏那一带（x 12 到 120）。
/// 水平防居中由顶部场景的断言覆盖：两处共用同一段布局代码，那里已在防。
fn assert_tab_bar_on_left(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let height = buffer.height() - 2 * MARGIN;
    let in_bar = count_active_tab_fill(buffer, 10, 122, 0, height);
    assert!(
        in_bar > 300,
        "左侧标签栏里应当有当前标签的填充底，实际只有 {in_bar} 个像素"
    );
}

#[test]
fn render_panel_snapshots() {
    install_platform();

    // 场景一：深色外观。顶部标签栏、图标 64，依次看系统工具分页与两个用户分页。
    // "浏览器"故意不给图标，连同失效的那一条一起看占位与角标。
    // 主题显式深色：默认设置是跟随系统，快照平台返回的是浅色偏好（见场景七）
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        let shot = snapshot(
            &windows.main,
            "01-system-tab-top-64",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_tab_bar_on_top(&shot);
        assert_no_tab_bar_in_middle(&shot);
        select_tab(&app, 1, &["cmd.exe", "gone"]);
        let shot = snapshot(
            &windows.main,
            "02-user-tab-top-64",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        // 切到"常用"之后，选中芯片的填充底应当在第二个芯片上。只数芯片顶部没有文字的
        // 那条（y 8 到 16）：文字抗锯齿的边缘亮度正好落在填充的判定带里，会冒充残留
        assert!(
            count_active_tab_fill(&shot, 0, 120, 8, 16) < 20,
            "切走之后，第一个标签上不该还留着当前页的填充底"
        );
        assert!(
            count_active_tab_fill(&shot, 126, 238, 8, 16) > 300,
            "切过去之后，第二个标签上应当有当前页的填充底"
        );
        assert_tab_bar_on_top(&shot);
        select_tab(&app, 2, &["gone"]);
        snapshot(
            &windows.main,
            "03-small-tab-top-64",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );

        // 搜索覆盖层：用拼音首字母搜
        app.set_search_query("wx".into());
        app.invoke_search_query_changed("wx".into());
        fill_icons(&["wechat old"]);
        let hits = app.get_search_hits().row_count();
        assert!(hits >= 3, "搜索 wx 应当命中多条，实际 {hits} 条");
        snapshot(
            &windows.main,
            "04-search-overlay",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
    }

    // 场景二：左侧标签栏，图标 96
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            icon_size: 96,
            tab_bar: TabBarPos::Left,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Left, 96),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        select_tab(&app, 1, &[]);
        let shot = snapshot(
            &windows.main,
            "05-user-tab-left-96",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_tab_bar_on_left(&shot);
    }

    // 场景三：浅色主题，连同搜索覆盖层
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: Theme::Light,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        select_tab(&app, 1, &["gone"]);
        snapshot(
            &windows.main,
            "06-user-tab-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );

        app.set_search_query("wx".into());
        app.invoke_search_query_changed("wx".into());
        fill_icons(&[]);
        snapshot(
            &windows.main,
            "07-search-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
    }

    // 场景三B：跟随系统的默认外观。快照平台的假系统偏好是浅色，
    // 所以跟随系统在这里渲染为浅色（深色由场景一的显式深色覆盖）
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &Settings::default(),
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        let shot = snapshot(
            &windows.main,
            "14-default-system-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_tab_bar_on_top(&shot);
        assert_no_tab_bar_in_middle(&shot);
    }

    // 场景三C：设置覆盖层（右上角三横线）。浅色。主题行里"跟随系统"选中芯片的
    // 中性填充落在探针的亮度差带里
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: Theme::Light,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_open_settings();
        app.set_settings_theme(0);
        app.set_settings_autostart(true);
        app.set_settings_hide_icons(false);
        advance_clock();
        let shot = snapshot(
            &windows.main,
            "15-settings-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        // 气泡 336 宽，高取 min(376, 面板高 - 标签栏 - 16)：默认 720x520 面板下高 376，挂在标签栏
        // 下方 8（面板坐标 x 376..712、y 60..436）。(536,88) 是气泡内 (160,28)，标题行里标题与
        // 关闭按钮之间的空白；(100,460) 在气泡下边界之外，仍是面板底（气泡没盖全窗）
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
        // 另外三页各出一张：页码由 Rust 写入，四页叠在内容区的同一位置。
        // 气泡里只有勾选框、开关打开态与色卡的强调色点用到蓝，数蓝像素就能分清停在哪一页：
        // 主题页没有蓝，配色页十二张卡各一个强调色点，通用页两个开关，工具页九个勾选框
        let accent =
            |shot: &SharedPixelBuffer<Rgb8Pixel>| count_pixels(shot, 376, 60, 712, 436, is_accent);
        let theme_page = accent(&shot);
        assert!(
            theme_page < 20,
            "主题页不该有蓝，实际 {theme_page} 个蓝像素"
        );
        app.set_settings_page(1);
        let palette = snapshot(
            &windows.main,
            "17-settings-palette-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        let palette_accent = accent(&palette);
        let palette_white = count_white_in_accent(&palette, 376, 60, 712, 436);
        assert!(
            palette_accent >= 20 && palette_white == 0,
            "配色页有蓝色强调点但没有蓝底白点（那是开关和勾选框），实际 {palette_accent} 蓝、{palette_white} 白",
        );
        app.set_settings_page(2);
        let general = snapshot(
            &windows.main,
            "18-settings-general-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        let general_accent = accent(&general);
        // 两个打开的开关（开机自启、托盘图标）：各一块蓝加一个白圆点，各约五百蓝、二百三十白。
        // 配色页的蓝像素数与一个开关挨得很近（三百多对五百），所以再看蓝底上有没有白点把它分开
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
        // 关掉托盘图标：这一行的开关熄灭，开机自启那一行不受影响
        app.invoke_settings_tray_icon_changed(false);
        advance_clock();
        let tray_off = snapshot(
            &windows.main,
            "18b-settings-general-tray-off-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        let off_switch = count_pixels(&tray_off, 650, 236, 706, 276, is_accent);
        assert_eq!(off_switch, 0, "关掉托盘图标后第二行的开关不该再有蓝");
        let autostart_switch = count_pixels(&tray_off, 650, 170, 706, 212, is_accent);
        assert!(
            autostart_switch >= 450,
            "关掉托盘图标不该影响开机自启的开关，实际 {autostart_switch} 个蓝像素"
        );
        app.set_settings_page(3);
        let tools = snapshot(
            &windows.main,
            "19-settings-tools-light",
            true,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        let tools_accent = accent(&tools);
        assert!(
            tools_accent >= 2000,
            "工具页默认九个勾选框都该是蓝的，实际 {tools_accent} 个蓝像素"
        );
        // 勾号用路径画，不靠字体字形，快照里也该看得到：第一个勾选框里有白色像素。
        // 勾号用路径画，不靠字体字形，快照里也该看得到：第一个勾选框里有朝勾号色的笔画
        let check = check_mark_pixels(
            &tools,
            &icondock_core::model::theme_tokens(ColorFamily::Blue, false),
        );
        assert!(
            check >= 10,
            "第一个勾选框里应当画出白色勾号，实际 {check} 个像素"
        );
    }

    // 场景三D：紫色家族深色。多家族查表的代表场景：色值正确性由 core 的
    // 常量表单测把守，这里只确认查表后的深色外观真的出了图
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: Theme::Dark,
            color_family: ColorFamily::Purple,
            ..Settings::default()
        };
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        snapshot(
            &windows.main,
            "16-purple-family-dark",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
    }

    // 场景三E：参考站精选的八套各出一张。它们只有本色一组，面板底逐像素等于原站的
    // 第一个色值；主题从浅切到深，面板内部一个像素都不变（此前亮变体被稀释成近白，
    // 切换配色看不出变化）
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
        let under_light = snapshot(&windows.main, name, mica_light, PANEL_WIDTH, PANEL_HEIGHT);
        let at = pixel_at(&under_light, 100, 460);
        assert_eq!(
            [at.r, at.g, at.b],
            background,
            "{name} 的面板底应当逐像素是原站的第一个色值"
        );
        // 强调色偏亮的几套，强调色块上的勾号用深色（on-primary）才压得住：工具页第一个
        // 勾选框内部应当有一道朝勾号色一侧的笔画，不是写死的白。线条有抗锯齿，
        // 按亮度落在"强调色底与勾号色的中点"的哪一侧数，不按精确色值找
        let tokens = icondock_core::model::theme_tokens(family, true);
        if luma(hex_rgb(tokens.on_primary)) < 128.0 {
            app.invoke_open_settings();
            app.set_settings_page(3);
            advance_clock();
            let tools = snapshot(
                &windows.main,
                &format!("{name}-tools"),
                mica_light,
                PANEL_WIDTH,
                PANEL_HEIGHT,
            );
            let check = check_mark_pixels(&tools, &tokens);
            assert!(
                check >= 10,
                "{name}：第一个勾选框里应当画出深色勾号，实际 {check} 个像素"
            );
            // 通用页打开的开关：轨道是强调色，圆点也跟着 on-primary 走。只数圆点那一块，
            // 轨道其余部分是纯强调色，四角是气泡底，都不数
            app.set_settings_page(2);
            advance_clock();
            let general = snapshot(
                &windows.main,
                &format!("{name}-general"),
                mica_light,
                PANEL_WIDTH,
                PANEL_HEIGHT,
            );
            // 轨道在面板坐标 x 658..695、y 181..202，圆点开着时靠右，在 x 676..693、y 183..200
            let dot = count_toward_ink(&general, &tokens, 677, 184, 693, 200);
            assert!(
                dot >= 200,
                "{name}：开关的圆点应当是深色，实际 {dot} 个像素"
            );
        }
        drop((app, windows));
        // 主题换成深色再画一张（不落盘），面板内部应当一模一样；圆角边缘外透出的是模拟桌面，不去比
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

    // 场景四：一个分页里的条目多到要滚动，第一行必须还在标签栏下面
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
        let shot = snapshot(
            &windows.main,
            "12-grid-scrolls",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_grid_first_row_intact(&shot);
    }

    // 场景五：条目的右键菜单。在第一个条目（左上角，图标中心）上按右键。
    // 菜单底断言是深色值，主题显式深色
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        // 切到"常用"分页：系统条目的菜单没有管理员项，勾号只在用户条目上出现
        select_tab(&app, 1, &[]);
        fill_icons(&[]);
        // 给第一个条目开"始终以管理员身份运行"：菜单里"始终以管理员身份运行"
        // 一项才带勾号，路径画的勾号在快照里才验证得到（像素断言见下方）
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
        let shot = snapshot(
            &windows.main,
            "13-context-menu",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_context_menu_at(&shot);
        // 菜单勾号的像素断言：第一条开了"始终以管理员身份运行"，菜单第三行左侧
        // 的勾号是路径画的强调色勾。区域与笔画上的点取自换实现前后快照的差异
        // 包围盒（pngdiff 量得），周围没有别的彩色控件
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
    }

    // 场景五之二：分页空白处的右键菜单，末尾是一条分隔线和"退出 IconDock"。
    // 托盘图标可以在设置里关掉，关掉之后这里是唯一的退出入口。菜单底断言是深色值，主题显式深色
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        };
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        fill_icons(&[]);
        // 右键按在网格下方的空白处，菜单的左上角就落在这里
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
        let shot = snapshot(
            &windows.main,
            "13-blank-context-menu",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_blank_menu_at(&shot);
    }

    // 场景六：关机前的确认框，应当在面板正中。确认框的边线断言是深色值，
    // 主题显式深色
    {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = Settings {
            theme: icondock_core::model::Theme::Dark,
            ..Settings::default()
        };
        let (app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        app.invoke_entry_activated(
            system_entry_id(icondock_core::model::SystemTool::Shutdown).into(),
        );
        let shot = snapshot(
            &windows.main,
            "08-confirm-dialog",
            false,
            PANEL_WIDTH,
            PANEL_HEIGHT,
        );
        assert_dialog_centered(&shot);
    }

    // 场景七、八：添加窗口，深色与浅色各一张。选中两条规定看芯片的选中态
    for (name, light) in [("09-add-window", false), ("10-add-window-light", true)] {
        let dir = tempfile::tempdir().expect("建临时目录不应失败");
        let settings = if light {
            Settings {
                theme: Theme::Light,
                ..Settings::default()
            }
        } else {
            // 深色变体显式深色：默认设置是跟随系统，快照平台返回浅色偏好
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
        // 选中条目的记号是路径画的勾号（强调色），落在条目行末端的勾号列里。
        // 位置取自改动前后快照的差异包围盒（pngdiff 量得，勾号笔画上的纯色点在
        // 面板 (546,196)），两条选中的库条目恰好一深一浅两种主题都盖到。
        // 原实现用字体字形，快照环境不渲染它，这块区域一个强调色像素都数不出来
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

    // 场景九：属性窗口，浅色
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

/// 网格要滚动时第一行还在原位：第一个图标格的中心是图标色块，它与标签栏之间的留白里没有。
/// 可视区容器只写了尺寸没写位置的话会被摆在视口正中，行数一多第一行就上移到标签栏底下
fn assert_grid_first_row_intact(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let pad = super::grid::GRID_PAD as u32;
    let top = super::grid::TAB_BAR_H as u32;
    let saturation = |y: u32| {
        let x = pad + 32;
        let p = pixel_at(buffer, x, y);
        p.r.max(p.g).max(p.b) - p.r.min(p.g).min(p.b)
    };
    // 64 像素的图标格，中心在内边距往下 32
    assert!(
        saturation(top + pad + 32) > 40,
        "网格要滚动时，第一行的第一个图标格中心应当是图标色块：第一行被整体上移了"
    );
    assert!(
        saturation(top + pad / 2) < 12,
        "标签栏与第一行之间的留白里不该有图标：第一行被整体上移了"
    );
}

/// 条目的右键菜单是一张跟随主题的卡片，左上角就在右键按下的位置上。
/// 条目的坐标要加上它所在行的那一段，漏了的话菜单会弹到鼠标的左上方；
/// 弹出层的尺寸要写在它自己身上，位置是相对内容区的：这两处写错时它要么整个不出来，
/// 要么跑到窗口边上。库里自带的菜单在这里会是一块白
fn assert_context_menu_at(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    // 右键按在第一个图标格的中心：内容区 (52, 52)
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
    // 菜单底是 #3a3a3c，宽 196。取样点避开行里的文字，也避开左上角（鼠标停在那里，行会高亮）
    const MENU: [u8; 3] = [0x3a, 0x3a, 0x3c];
    near(left + 100, top + 110, MENU, "右键菜单的底");
    near(left + 188, top + 110, MENU, "右键菜单的底");
    // 面板底的亮度是 40：菜单右缘之外、下缘之外都应当回到它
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

/// 分页空白处的右键菜单：左缘落在右键按下的 x 上，末尾是一条分隔线和"退出 IconDock"。
/// 托盘图标在设置里关掉之后这里是唯一的退出入口，所以退出项在不在要锁住。
/// 取样点避开行里的文字，也避开四个圆角
fn assert_blank_menu_at(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    // 右键按在面板 (100, 400)。菜单高 129，从这里起放不下，贴着面板下缘：
    // 外框落在 x 100..295、y 391..519，分隔线在 y 483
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
    // 沿菜单靠右的一列从上往下：边框、三行的底、分隔线、退出一行的底、边框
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
    // 退出是普通项，不是蓝色的强调项
    let blue = count_pixels(buffer, 100, 391, 296, 520, is_accent);
    assert_eq!(blue, 0, "空白菜单里不该有强调色，实际 {blue} 个蓝像素");
}

/// 独立窗口的"窗框"：底色跟得上主题，标题文字在顶部那一条里。
/// 标题条只写了尺寸没写位置时会被摆到窗口正中，顶部就空了；主题没单独设置时浅色下仍是深色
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
    // 标题条高 52，标题 17 号字，文字落在 y 14 到 38 之间；关闭按钮在右端，不进这段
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

/// 添加窗口列表里第 `index` 条（筛选结果里的位置）的图标格中心。
/// 对应 add_window.slint 的排布：标题条 52，内边距 24，搜索框 44，筛选行 32，中间两处间距 12，
/// 每行 3 条、行高 44、行距 4，条目内容从左边 8 起，图标 28 在条目里垂直居中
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

/// 添加窗口的条目有图标。图标是按条目标识分发的，只在添加窗口里出现的条目
/// （还没加入任何分页）也必须能收到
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

/// 确认框（360x200，卡片式）盖在面板正中。卡片的实底比面板亮一级，四周再有一圈细线，
/// 所以看的是四条边的中点：那里有细线，面板四边与卡片内部都没有。
fn assert_dialog_centered(buffer: &SharedPixelBuffer<Rgb8Pixel>) {
    let (w, h) = (PANEL_WIDTH as i32, PANEL_HEIGHT as i32);
    let (dw, dh) = (360, 200);
    let left = (w - dw) / 2;
    let top = (h - dh) / 2;
    // 细线是卡片实底（亮度 50）上叠 12% 的白，亮度约 75；面板底 40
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
        // 卡片内部左下角的留白：只有实底
        (left + 20, top + dh - 20),
    ] {
        assert!(
            !is_line(x, y),
            "({x},{y}) 处不该是确认框的边线：面板四边与卡片内部都没有细线"
        );
    }
}

/// 搜索结果的序号是它在结果列表里的位置：界面高亮、上下键、回车启动靠它对齐。
/// 曾经填的是应用库里的下标，高亮的行和回车启动的行对不上。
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

/// 拖动第二行里的条目，落点按它在滚动区里的真实位置算。
/// 界面传上来的坐标曾经漏掉条目所在行的那一段，第二行往后每一条都被算到上面几行去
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
    // "常用"分页有 11 个条目
    select_tab(&app, 1, &[]);
    let cols = grid::grid_columns(PANEL_WIDTH as f32, 64);
    assert_eq!(cols, 8, "720 宽、64 像素档应当是 8 列，第二行才有 3 个条目");
    let order =
        || super::dispatch(|st| st.layout.tabs[0].entries.clone()).expect("界面状态应当还在");
    let before = order();
    assert_eq!(before.len(), 11, "样例的\"常用\"分页应当有 11 个条目");

    let (pad, gap, name_area, icon) = (grid::GRID_PAD, grid::GRID_SP, grid::CELL_NAME_AREA, 64.0);
    // 第二行第 n 格的中心。事件坐标是相对窗口的：内容区在标签栏下面，先加上标签栏的高度
    let y = grid::TAB_BAR_H + pad + icon + name_area + gap + icon / 2.0;
    let at = |col: f32| slint::LogicalPosition::new(pad + col * (icon + gap) + icon / 2.0, y);
    let left = slint::platform::PointerEventButton::Left;
    windows
        .main
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: at(0.0),
            button: left,
        });
    // 先越过拖动阈值（6 像素）进入拖动，再挪到目标格上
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

    // 放手之后，原来在下标 8 的那一条挪到了末尾
    let mut expected = before[..8].to_vec();
    expected.extend_from_slice(&before[9..]);
    expected.push(before[8].clone());
    assert_eq!(order(), expected, "原来在下标 8 的条目应当被挪到末尾");
}

/// 系统分页按真实手势拖动（按下、越过阈值、挪到第一格、松手）之后：第 0 格换成"重启"的
/// 矢量图标，拖动状态也收干净。动作类工具的图标是 Theme.accent 画的线条，快照里数强调蓝像素；
/// 拖动前第 0 格是"此电脑"的假图标色块，没有蓝。锁住"松手后条目真的停在新位置"，不只是数据改了。
///
/// 复位的断言走真实手势才成立：界面在松手回调里复位 `drag-active` 与指示线，而回调里调用的
/// `entry-dropped` 会重建行模型，发出回调的那一行随之被释放，之后再回头给根属性赋值会被整条
/// 跳过。所以复位必须写在调用 `entry-dropped` 之前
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
    let before = snapshot(
        &windows.main,
        "28-system-tab-before-tool-drag",
        false,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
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

    // 按真实手势把"重启"（默认末位，第二行第一格）拖到第 0 格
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
    // 挪出 6 像素的拖动阈值，才算开始拖动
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

    let after = snapshot(
        &windows.main,
        "29-system-tab-after-tool-drag",
        false,
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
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
    // 松手后拖动状态收干净：指示线撤掉，drag-active 复位（不复位的话下一次单击会被当成拖动放手）
    assert!(!app.get_drag_indicator_visible(), "松手后指示线应当撤掉");
    assert_eq!(indicator(&after), 0, "松手后面板上不该再留着指示线");
    assert!(
        !app.get_drag_active(),
        "松手后 drag-active 应当复位，否则下一次单击会被当成拖动放手"
    );
}

/// 添加窗口里每一项的序号是它在筛选结果里的位置：点击时逻辑侧拿它去查筛选结果。
/// 填成应用库下标的话，没有筛选时恰好相等看不出来，一筛选就点 A 加 B。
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
