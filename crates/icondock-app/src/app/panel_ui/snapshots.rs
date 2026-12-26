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

/// 样例布局的"常用"分页换成 40 个条目：64 像素档、720 宽时是 5 行，多到网格要滚动。
/// 条目少的分页看不出滚动区的容器有没有被居中（内容不超过视口时偏移恰好是 0）
fn sample_layout_many(tab_bar: TabBarPos, icon_size: u32) -> Layout {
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
/// 返回的面板、三个内存窗口与假平台都归调用方，测试借假平台查看启动请求。
pub(super) fn build_panel(
    dir: &Path,
    layout: &Layout,
    settings: &Settings,
    scan: &[ScannedTarget],
) -> (App, PanelWindows, Arc<FakePlatform>) {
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
        let variant_of = |item: &icondock_core::library::LibraryItem| {
            item.target
                .display()
                .and_then(|d| d.icon.clone())
                .unwrap_or_default()
        };
        // 网格里的条目，加上搜索结果里来自应用库的条目。
        // 动作类系统工具跳过：真实提取对它们返回空，界面画的是矢量图标，
        // 这里填了假图标就会把矢量分支盖住
        let mut keys: Vec<(IconKey, String)> = st
            .identity_cells
            .keys()
            .filter(|identity| {
                !st.library.iter().any(|item| {
                    item.target.identity_key() == **identity
                        && matches!(
                            item.target,
                            Target::System { ref tool } if tool.is_action_only()
                        )
                })
            })
            .map(|identity| {
                (
                    IconKey::new(identity.clone(), size, ""),
                    identity.to_owned(),
                )
            })
            .collect();
        for &lib in &st.hits_library_index {
            if let Some(item) = st.library.get(lib) {
                if matches!(
                    item.target,
                    Target::System { ref tool } if tool.is_action_only()
                ) {
                    continue;
                }
                let identity = item.target.identity_key();
                keys.push((
                    IconKey::new(identity.clone(), size, variant_of(item)),
                    identity,
                ));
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
                keys.push((
                    IconKey::new(identity.clone(), size, variant_of(item)),
                    identity,
                ));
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

/// 把一个窗口显示出来、设成给定尺寸并画稳。
///
/// 内存窗口显示之后尺寸是 0x0，不设尺寸就什么都画不出来，弹出来的对话框也会按 0x0
/// 去摆位置。尺寸只能用窗口自己的默认尺寸：没有事件循环，从默认尺寸再变一次的话，
/// 窗口里的边框、圆角和内容会新旧尺寸混在一起，画出来的图不可信。
/// 面板缩小后的布局留给人工验证。
fn show_window(window: &MinimalSoftwareWindow, width: u32, height: u32) {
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
pub(super) const PROPS_HEIGHT: u32 = 380;

/// 画一张图存成 PNG，并把合成好的画面返回给调用方检查。
///
/// 渲染用的是带透明通道的画布，画完再合成到一层背景上。背景取 Mica 的大致亮度
/// （真实颜色随壁纸变化，这里只求观感接近），四周再留一圈桌面色，圆角和边框才看得出。
fn snapshot(
    window: &MinimalSoftwareWindow,
    name: &str,
    light: bool,
    width: u32,
    height: u32,
) -> SharedPixelBuffer<Rgb8Pixel> {
    let shot = draw_stable(window, name, width, height);
    let composed = composite(&shot, if light { MICA_LIGHT } else { MICA_DARK });

    let path = snapshot_dir().join(format!("{name}.png"));
    write_png(&path, &composed);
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

/// 一块区域里给定位置的那个像素（坐标是面板内的，不含边距）。
fn pixel_at(buffer: &SharedPixelBuffer<Rgb8Pixel>, x: u32, y: u32) -> Rgb8Pixel {
    buffer.as_slice()[((y + MARGIN) * buffer.width() + x + MARGIN) as usize]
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
        // 气泡是右上角一张 320 宽的白卡片（加高后从标签栏下缘一直延伸到面板下部）：
        // 主题行上方的卡片空白取到卡片底，左下方仍是面板底（没盖全窗）
        let in_pop = pixel_at(&shot, 650, 140);
        assert!(
            in_pop.r >= 252 && in_pop.g >= 252 && in_pop.b >= 252,
            "设置气泡的卡片底应当出现在右上角，实际 ({},{},{})",
            in_pop.r,
            in_pop.g,
            in_pop.b
        );
        let below = pixel_at(&shot, 100, 400);
        assert!(
            below.r < 250,
            "设置气泡只是右上角的小卡片，左下方应当还是面板底，实际 ({},{},{})",
            below.r,
            below.g,
            below.b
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
        let (_app, windows, _) = build_panel(
            dir.path(),
            &sample_layout(TabBarPos::Top, 64),
            &settings,
            &sample_scan(),
        );
        show_window(&windows.main, PANEL_WIDTH, PANEL_HEIGHT);
        fill_icons(&[]);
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
/// 对应 add_window.slint 的排布：标题条 52，内边距 20，搜索框 44，筛选行 32，中间两处间距 12，
/// 每行 3 条、行高 44、行距 4，条目内容从左边 10 起，图标 28 在条目里垂直居中
fn add_icon_center(index: usize) -> (u32, u32) {
    const PAD: u32 = 20;
    const LIST_TOP: u32 = 52 + PAD + 44 + 12 + 32 + 12;
    const ROW_STEP: u32 = 44 + 4;
    let cols = super::grid::ADD_ROW_CELLS as u32;
    let cell_w = (ADD_WIDTH - 2 * PAD - (cols - 1) * 4) / cols;
    let (col, row) = (index as u32 % cols, index as u32 / cols);
    (
        PAD + col * (cell_w + 4) + 10 + 14,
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
