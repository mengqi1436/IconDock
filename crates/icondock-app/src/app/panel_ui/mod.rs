//! 面板界面的应用状态与 Slint 接线（M4）。
//!
//! 线程模型（方案 7.2）：主线程独占 Slint 组件；扫描与取图标放 `std::thread::spawn`
//! 后台线程，结果经 `slint::invoke_from_event_loop` 回主线程改模型——`slint::Weak`
//! 与 `Rc` 不能跨线程，所以线程闭包只携带 `Arc<dyn Platform>` 与数据本体。
//!
//! 数据到界面：Slint 侧 `VecModel`，行分组网格是"行的模型，每行内嵌条目模型"
//! （G2 探针结构）。条目结构体在 `ui/common.slint` 里 `export struct`（W1 结论：
//! 方向只能 .slint → Rust）。
//!
//! 持久化：启动时读设置与布局（`Recovered` 时按默认值继续并打一行日志）；
//! 每次布局改动后 `save_layout`（先 `Settings::sync_panel`）。
//!
//! 本模块挂在 `app` 模块之下（`src/app/panel_ui/`），因为 `main.rs` 不允许改动，
//! 无法在 crate 根注册新模块；`app.rs` 里 `pub mod panel_ui;` 一行即可挂上。

mod actions;
#[cfg(test)]
mod add_scroll_tests;
#[cfg(test)]
mod click_debounce_tests;
#[cfg(test)]
mod close_request_tests;
#[cfg(test)]
mod doc_shots;
mod grid;
#[cfg(test)]
mod grid_scroll_tests;
#[cfg(test)]
mod grid_width_tests;
#[cfg(test)]
mod icon_queue_tests;
mod icons;
mod menus;
#[cfg(test)]
mod open_location_tests;
#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod scan_invalid_tests;
#[cfg(test)]
mod scrollbar_tests;
#[cfg(test)]
mod search_collapse_tests;
mod search_ui;
#[cfg(test)]
mod settings_sync_tests;
#[cfg(test)]
mod snapshots;
#[cfg(test)]
mod swatch_tests;
#[cfg(test)]
mod tab_create_tests;
#[cfg(test)]
mod tab_scroll_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tool_menu_tests;
#[cfg(test)]
mod tool_reorder_tests;
#[cfg(test)]
mod tray_icon_tests;
#[cfg(test)]
mod tray_reentry_tests;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use icondock_core::layout_ops;
use icondock_core::library::{self, LibraryInput, LibraryItem};
use icondock_core::model::{self, Display, IdGenerator, Layout, Settings, SystemTool, Target};
use icondock_core::platform::{
    LaunchRequest, LibrarySource, Platform, PlatformResult, RgbaIcon, ScannedTarget,
};
use icondock_core::storage;

use icondock_core::library::{EntryType, LibraryQuery, TypeFilter};
use icondock_core::search::NameIndex;

use crate::geometry::JsonGeometryStore;
use crate::hotkey::{self, CaptureOutcome, HotkeyHandle};
use crate::panel::PopupCounter;
use crate::App;
use crate::FamilySwatch;
use crate::Theme;
use crate::{AddRow, AddWindow, MenuEntry, PropsWindow, SearchHit, UiEntry, UiRow, UiTab};

use actions::{tool_slug, SYSTEM_ENTRY_PREFIX};
use icons::{icon_key_for, IconCache, IconKey};
use menus::{action, BlankMenuAction};

/// 热键录制的无输入超时。点外面关掉气泡那条关闭路径感知不到，超时兜底把
/// 录制态收回来，热键最多被吞这么久；正常录制几秒内就结束，远够用。
const HOTKEY_RECORDING_TIMEOUT: Duration = Duration::from_secs(15);

/// 同一条目重复点击的防抖窗口。桌面图标的使用习惯是双击，网格条目与添加窗口的
/// 单击都没有界面层去抖，同一条目 400 毫秒内的第二次点击在这里吞掉。
const DOUBLE_CLICK_DEBOUNCE: Duration = Duration::from_millis(400);

/// 当前选中的分页：系统工具分页不在 `layout.tabs` 里，用 `System` 表示。
#[derive(Debug, Clone, PartialEq, Eq)]
enum TabRef {
    System,
    Tab(String),
}

/// 右键菜单当前的上下文目标。
#[derive(Debug, Clone)]
enum MenuCtx {
    /// 条目（含系统工具条目，以 `system:` 前缀区分）
    Entry(String),
    /// 标签（模型下标）
    Tab(usize),
    /// 分页空白处
    Blank,
}

/// 重命名框当前的上下文目标。
#[derive(Debug, Clone)]
enum RenameCtx {
    Tab(String),
    Entry(String),
}

/// 添加窗口的筛选与多选状态。
#[derive(Debug, Default)]
struct AddView {
    query: String,
    type_filter: TypeFilter,
    only_new: bool,
    /// 多选的条目（`library` 下标）
    selected: std::collections::BTreeSet<usize>,
    /// Shift 范围选择的锚点（筛选后列表的下标）
    anchor: usize,
}

/// 面板的全部应用状态。只在主线程存活（thread_local）。
struct UiState {
    app: slint::Weak<App>,
    platform: Arc<dyn Platform>,
    popups: Rc<PopupCounter>,
    store: JsonGeometryStore,
    config_dir: PathBuf,

    layout: Layout,
    settings: Settings,
    ids: IdGenerator,
    current: TabRef,

    /// 最近一次扫描结果与合并后的应用库视图
    scan: Vec<ScannedTarget>,
    library: Vec<LibraryItem>,
    /// 目标标识 → 扫描名（显示名兜底用）
    scanned_names: HashMap<String, String>,
    /// 布局目标 ID → 是否失效（来自应用库视图）
    invalid_by_target: HashMap<String, bool>,
    /// AppsFolder 里现存的 AUMID（失效判定用）
    known_aumids: std::collections::HashSet<String>,
    /// 最近一次扫描的失效判定表（目标 → 是否失效），随扫描结果一起带回主线程。
    /// 重建视图先查它，表里没有的目标才主线程现算
    scan_invalid: HashMap<Target, bool>,
    /// 与 `library` 平行的名称索引缓存（搜索用）
    search_cache: search_ui::IndexCache,

    tabs_model: Rc<VecModel<UiTab>>,
    rows_model: Rc<VecModel<UiRow>>,
    hits_model: Rc<VecModel<SearchHit>>,
    /// 配色页的十二张家族色卡（apply_look 重建：参考站八套始终是原站五色，原创四套按当前亮暗变体）
    color_swatches_model: Rc<VecModel<FamilySwatch>>,
    tab_menu_model: Rc<VecModel<MenuEntry>>,
    /// 覆盖层命中项对应的 `library` 下标
    hits_library_index: Vec<usize>,

    icon_cache: IconCache,
    /// 取不到图标的键（负缓存，避免每次刷新重复发起注定失败的提取）
    icon_failed: std::collections::HashSet<IconKey>,
    icon_inflight: usize,
    /// 名额满时排队的提取请求（目标随键存：搜索与添加窗口的条目不在当前分页
    /// 布局里，出队时反查不可靠）
    icon_queue: VecDeque<(IconKey, Target)>,
    /// 目标标识 → 条目在行模型里的 (行, 列)，图标异步到达时定位更新
    identity_cells: HashMap<String, Vec<(usize, usize)>>,

    /// 内容区逻辑宽度（grid-width-changed 回调维护）
    content_width: f32,
    /// 当前窗口缩放（图标物理尺寸 = 档位 x 缩放）
    window_scale: f32,
    hibernate_ok: bool,
    scanning: bool,
    /// 扫描进行中又收到补全请求：本次结束后再扫一轮（拖入/选择文件/重新定位的快捷方式）
    scan_again: bool,

    menu_ctx: MenuCtx,
    confirm_ctx: Option<SystemTool>,
    rename_ctx: Option<RenameCtx>,
    /// 热键录制里是否已经等到过主键（纯 Win 松开时提示用）
    hotkey_waited_main: bool,
    /// 录制无输入超时：点外面关掉气泡那条路径感知不到关闭，超时把录制态收回来
    hotkey_record_timer: slint::Timer,
    /// 拖动最近一次落点（放手提交时用）
    last_drop: usize,
    /// 上一次有效点击的键与时刻（启动与添加的防抖用，键带来源前缀）
    last_click: Option<(String, Instant)>,
    /// 当前分页是否需要重算列数（窗口宽度可能早于首次 show 变化）
    cols: usize,

    // ---- 添加窗口（强句柄保活在状态里，hide 只是藏起来） ----
    add: AddWindow,
    add_rows_model: Rc<VecModel<AddRow>>,
    /// 筛选后列表（元素是 `library` 下标），条目单击/多选都按它换算
    add_shown: Vec<usize>,
    add_identity_cells: HashMap<String, Vec<(usize, usize)>>,
    add_view: AddView,
    /// 属性窗口当前编辑的条目
    props: PropsWindow,
    props_ctx: Option<String>,
}

impl UiState {
    /// 主线程上取 Slint 组件。
    fn with_app<R>(&self, f: impl FnOnce(&App) -> R) -> Option<R> {
        self.app.upgrade().map(|app| f(&app))
    }

    /// 图标的物理像素边长（档位 x 当前缩放）。
    fn phys_icon_size(&self) -> u32 {
        let logical = self.layout.panel.icon_size.max(16);
        ((logical as f32) * self.window_scale).round().max(16.0) as u32
    }

    /// 当前用户分页 ID（系统工具分页返回 None）。
    fn current_tab_id(&self) -> Option<&str> {
        match &self.current {
            TabRef::System => None,
            TabRef::Tab(id) => Some(id),
        }
    }

    /// 应用外观：按设置判深浅（跟随系统读系统的应用深浅色偏好；原站精选的八套只有
    /// 本色一组，亮暗跟它自己的底色走），再按（配色家族, 亮暗）查 core 的常量表写入
    /// 15 个颜色 token——三个窗口各一份主题对象都要写。同时重建配色行的家族色卡预览，
    /// 把网格与标签栏的几何交给界面：数值只在 `grid` 里定义，落点换算也用同一组。
    /// 面板每次唤出（panel_shown）也走这里，系统深浅切换后唤出即生效。
    fn apply_look(&self) {
        let theme_dark = match self.settings.theme {
            icondock_core::model::Theme::Light => false,
            icondock_core::model::Theme::Dark => true,
            icondock_core::model::Theme::System => !self.platform.system_prefers_light(),
        };
        let dark = model::resolves_dark(self.settings.color_family, theme_dark);
        let tokens = model::theme_tokens(self.settings.color_family, dark);
        let set_colors = |theme: &Theme| {
            theme.set_dark(dark);
            theme.set_panel_bg(slint_color(tokens.panel_bg));
            theme.set_window_bg(slint_color(tokens.window_bg));
            theme.set_menu_bg(slint_color(tokens.menu_bg));
            theme.set_button(slint_color(tokens.button));
            theme.set_selected_bg(slint_color(tokens.selected_bg));
            theme.set_tile(slint_color(tokens.tile));
            theme.set_hover(slint_color(tokens.hover));
            theme.set_accent(slint_color(tokens.accent));
            theme.set_primary_bg(slint_color(tokens.primary_bg));
            theme.set_on_primary(slint_color(tokens.on_primary));
            theme.set_text(slint_color(tokens.text));
            theme.set_text_dim(slint_color(tokens.text_dim));
            theme.set_border(slint_color(tokens.border));
            theme.set_danger(slint_color(tokens.danger));
            theme.set_warning(slint_color(tokens.warning));
        };
        // 色卡预览一起重建：原创四套的五个点跟当前亮暗变体走，原站八套始终是原站的五个色值
        self.color_swatches_model.set_vec(build_swatches(dark));
        let icon = self.layout.panel.icon_size;
        let left = matches!(
            self.layout.panel.tab_bar,
            icondock_core::model::TabBarPos::Left
        );
        // 主题对象在每个窗口里各有一份。添加窗口与属性窗口是独立的顶层窗口，要各自设置
        set_colors(&self.add.global::<Theme>());
        set_colors(&self.props.global::<Theme>());
        self.with_app(|app| {
            set_colors(&app.global::<Theme>());
            app.set_icon_size(icon as i32);
            // 格子宽有最小保底（小图标档标签放得下），与列数、落点换算共用一个来源
            app.set_cell_w(grid::cell_size(icon).0);
            app.set_tab_bar_left(left);
            app.set_grid_pad(grid::GRID_PAD);
            app.set_grid_gap(grid::GRID_SP);
            app.set_cell_name_area(grid::CELL_NAME_AREA);
            app.set_tab_bar_h(grid::TAB_BAR_H);
            app.set_tab_bar_w(grid::TAB_BAR_W);
            app.set_tab_w(grid::TAB_CHIP_W);
            app.set_tab_h(grid::TAB_CHIP_H);
            app.set_tab_gap(grid::TAB_GAP);
            app.set_tab_pad(grid::TAB_PAD);
        });
    }

    /// 重建标签栏模型：第一项固定"系统工具"（4.2），后面是用户分页。
    fn refresh_tabs(&mut self) {
        let mut tabs = vec![UiTab {
            id: SharedString::new(),
            name: "系统工具".into(),
            is_system: true,
        }];
        tabs.extend(self.layout.tabs.iter().map(|tab| UiTab {
            id: tab.id.clone().into(),
            name: tab.name.clone().into(),
            is_system: false,
        }));
        // 当前选中项若被删除，回退到第一项
        if let TabRef::Tab(id) = &self.current {
            if self.layout.find_tab(id).is_none() {
                self.current = TabRef::System;
            }
        }
        let selected = match &self.current {
            TabRef::System => 0,
            TabRef::Tab(id) => self
                .layout
                .tabs
                .iter()
                .position(|tab| tab.id == *id)
                .map(|p| p + 1)
                .unwrap_or(0),
        };
        self.tabs_model.set_vec(tabs);
        self.with_app(|app| app.set_current_tab(selected as i32));
    }

    /// 收集当前分页的条目并按需发起图标提取。
    fn collect_entries(&mut self) -> Vec<UiEntry> {
        struct Raw {
            entry_id: String,
            name: String,
            invalid: bool,
            dimmed: bool,
            key: IconKey,
            target: Option<Target>,
        }
        let mut raws: Vec<Raw> = Vec::new();

        match &self.current {
            TabRef::System => {
                let hibernate_ok = self.hibernate_ok;
                let size = self.phys_icon_size();
                for tool in actions::enabled_tools(&self.settings) {
                    let dimmed = tool == SystemTool::Hibernate && !hibernate_ok;
                    let key =
                        IconKey::new(format!("{SYSTEM_ENTRY_PREFIX}{}", tool.as_key()), size, "");
                    raws.push(Raw {
                        entry_id: actions::system_entry_id(tool),
                        name: tool.display_name().to_owned(),
                        invalid: false,
                        dimmed,
                        target: Some(Target::System { tool }),
                        key,
                    });
                }
            }
            TabRef::Tab(tab_id) => {
                let Some(tab) = self.layout.find_tab(tab_id) else {
                    return Vec::new();
                };
                let entry_ids = tab.entries.clone();
                for entry_id in entry_ids {
                    let Some(entry) = self.layout.entries.get(&entry_id) else {
                        continue;
                    };
                    let Some(target) = self.layout.targets.get(&entry.target) else {
                        continue;
                    };
                    let identity = target.identity_key();
                    let scanned = self.scanned_names.get(&identity).map(String::as_str);
                    let invalid = match self.invalid_by_target.get(&entry.target) {
                        Some(flag) => *flag,
                        // 布局里独有的目标（不在应用库视图里）：先查扫描带回的表，
                        // 查不到再现算
                        None => self.target_invalid(target),
                    };
                    let name = target.display_name(scanned);
                    let key = icon_key_for(target, self.phys_icon_size());
                    raws.push(Raw {
                        entry_id,
                        name,
                        invalid,
                        dimmed: false,
                        target: Some(target.clone()),
                        key,
                    });
                }
            }
        }

        let mut entries = Vec::with_capacity(raws.len());
        for raw in raws {
            let (icon, has_icon) = self.icon_or_request(&raw.key, raw.target.clone());
            entries.push(UiEntry {
                entry_id: raw.entry_id.into(),
                name: raw.name.into(),
                icon,
                has_icon,
                tool: raw
                    .target
                    .as_ref()
                    .map(actions::tool_slug)
                    .unwrap_or("")
                    .into(),
                invalid: raw.invalid,
                dimmed: raw.dimmed,
            });
        }
        entries
    }

    /// 缓存取图标；未命中且有余量时发起后台提取，名额满则排队等补发。
    /// 返回 (图, 是否有图)。
    fn icon_or_request(&mut self, key: &IconKey, target: Option<Target>) -> (Image, bool) {
        // 动作类系统工具（锁定、睡眠、关机、重启、休眠、注销）没有可取图标的
        // shell 对象，提取必定为空：直接占位，交给界面画矢量图标
        if matches!(
            target,
            Some(Target::System { ref tool }) if tool.is_action_only()
        ) {
            return (Image::default(), false);
        }
        if let Some(img) = self.icon_cache.get(key) {
            return (img.clone(), true);
        }
        if self.icon_failed.contains(key) || self.icon_cache.is_pending(key) {
            return (Image::default(), false);
        }
        let Some(target) = target else {
            return (Image::default(), false);
        };
        if self.icon_inflight < icons::MAX_INFLIGHT {
            self.icon_cache.mark_pending(key);
            self.icon_inflight += 1;
            self.spawn_icon(key.clone(), target);
            return (Image::default(), false);
        }
        // 名额满：排进队列，等在途的到达后由 refill_icons 补发。不记就永远丢了，
        // 一次刷新只能推进 4 张图标
        self.icon_queue.push_back((key.clone(), target));
        (Image::default(), false)
    }

    /// 后台线程提取图标，结果回主线程更新缓存与模型。
    fn spawn_icon(&self, key: IconKey, target: Target) {
        let platform = Arc::clone(&self.platform);
        let size = key.size;
        std::thread::spawn(move || {
            let result = platform.icon(&target, size);
            let _ = slint::invoke_from_event_loop(move || {
                dispatch(|st| st.icon_arrived(key, result));
            });
        });
    }

    /// 图标提取完成（主线程）。
    fn icon_arrived(&mut self, key: IconKey, result: PlatformResult<Option<RgbaIcon>>) {
        self.icon_inflight = self.icon_inflight.saturating_sub(1);
        match result {
            Ok(Some(rgba)) => {
                let img = to_image(&rgba);
                self.icon_cache.insert(key.clone(), img.clone());
                self.spread_icon(&key.identity, img);
            }
            Ok(None) => {
                // 取不到：负缓存，本次会话不再重试（显示默认占位）
                self.icon_cache.finish_pending(&key);
                self.icon_failed.insert(key);
            }
            Err(error) => {
                self.icon_cache.finish_pending(&key);
                self.icon_failed.insert(key.clone());
                eprintln!("[图标] 提取失败（{}）：{error}", key.identity);
            }
        }
        self.refill_icons();
    }

    /// 名额腾出后从队列补发：跳过已缓存、已失败、在途与过期档位的键，发起直到
    /// 名额满或队列空。每个到达腾一个名额，队列单调消化。
    /// 过期档位指键里的尺寸不等于当前档位：用户换过档位后，旧档位的键发起也是白做
    fn refill_icons(&mut self) {
        let size = self.phys_icon_size();
        while self.icon_inflight < icons::MAX_INFLIGHT {
            let Some((key, target)) = self.icon_queue.pop_front() else {
                return;
            };
            if key.size != size
                || self.icon_cache.get(&key).is_some()
                || self.icon_failed.contains(&key)
                || self.icon_cache.is_pending(&key)
            {
                continue;
            }
            self.icon_cache.mark_pending(&key);
            self.icon_inflight += 1;
            self.spawn_icon(key, target);
        }
    }

    /// 把一张图标分发到行模型与搜索覆盖层里所有引用该目标的位置。
    fn spread_icon(&mut self, identity: &str, img: Image) {
        let positions = self
            .identity_cells
            .get(identity)
            .cloned()
            .unwrap_or_default();
        for (r, c) in positions {
            let Some(mut row) = self.rows_model.row_data(r) else {
                continue;
            };
            let mut cells: Vec<UiEntry> = row.cells.iter().collect();
            if let Some(cell) = cells.get_mut(c) {
                if cell.entry_id.is_empty() {
                    continue;
                }
                cell.icon = img.clone();
                cell.has_icon = true;
                row.cells = ModelRc::from(Rc::new(VecModel::from(cells)));
                self.rows_model.set_row_data(r, row);
            }
        }
        // 搜索覆盖层
        for i in 0..self.hits_model.row_count() {
            let Some(mut hit) = self.hits_model.row_data(i) else {
                continue;
            };
            let Some(&lib) = self.hits_library_index.get(hit.index as usize) else {
                continue;
            };
            let Some(item) = self.library.get(lib) else {
                continue;
            };
            if item.target.identity_key() == identity {
                hit.icon = img.clone();
                hit.has_icon = true;
                self.hits_model.set_row_data(i, hit);
            }
        }
        // 添加窗口
        if self.add_open() {
            let positions = self
                .add_identity_cells
                .get(identity)
                .cloned()
                .unwrap_or_default();
            for (r, c) in positions {
                let Some(mut row) = self.add_rows_model.row_data(r) else {
                    continue;
                };
                let mut cells: Vec<crate::AddItem> = row.cells.iter().collect();
                if let Some(cell) = cells.get_mut(c) {
                    cell.icon = img.clone();
                    cell.has_icon = true;
                    row.cells = ModelRc::from(Rc::new(VecModel::from(cells)));
                    self.add_rows_model.set_row_data(r, row);
                }
            }
        }
    }

    /// 重建当前分页的行模型（列数随内容区宽度自适应）。
    fn refresh_rows(&mut self) {
        self.cols = grid::grid_columns(self.content_width, self.layout.panel.icon_size);
        let entries = self.collect_entries();
        // 记录目标标识 → (行, 列)，图标异步到达时按位置更新
        self.identity_cells.clear();
        for (i, entry) in entries.iter().enumerate() {
            let r = i / self.cols;
            let c = i % self.cols;
            let identity = if entry.entry_id.starts_with(SYSTEM_ENTRY_PREFIX) {
                entry.entry_id.to_string()
            } else {
                self.layout
                    .entries
                    .get(entry.entry_id.as_str())
                    .and_then(|e| self.layout.targets.get(&e.target))
                    .map(|t| t.identity_key())
                    .unwrap_or_default()
            };
            if !identity.is_empty() {
                self.identity_cells
                    .entry(identity)
                    .or_default()
                    .push((r, c));
            }
        }
        let rows: Vec<UiRow> = grid::chunk_rows(&entries, self.cols)
            .into_iter()
            .map(|cells| UiRow {
                cells: ModelRc::from(Rc::new(VecModel::from(cells))),
            })
            .collect();
        self.rows_model.set_vec(rows);
    }

    /// 一个目标的失效判定：先查扫描线程带回的表（[`scan_invalid`](UiState::scan_invalid)），
    /// 表里没有的目标（布局独有的手动条目等）才主线程现算。
    fn target_invalid(&self, target: &Target) -> bool {
        match self.scan_invalid.get(target) {
            Some(flag) => *flag,
            None => library::is_target_invalid(target, &self.known_aumids, self.platform.as_ref()),
        }
    }

    /// 扫描结果合并进应用库视图（后台线程回调后调用）。
    fn apply_scan(&mut self, scan: Vec<ScannedTarget>) {
        // 扫描结果里桌面快捷方式带解析快照：顺手补全布局里同路径的旧快捷方式
        if library::merge_resolved_from_scan(&mut self.layout, &scan) {
            self.persist();
        }
        self.scan = scan;
        self.rebuild_library();
        self.refresh_rows();
        self.refresh_add_rows();
    }

    /// 重建应用库视图与各映射（方案 6.3）。
    fn rebuild_library(&mut self) {
        self.scanned_names.clear();
        for scanned in &self.scan {
            self.scanned_names
                .insert(scanned.target.identity_key(), scanned.name.clone());
        }
        self.known_aumids = library::known_aumids(&self.scan);
        // 失效判定查扫描线程带回的表（快捷方式解析已在后台做完）。target_invalid
        // 就是「先查表、查不到再现算」的合并判定，包装成 Some 让视图直接采信
        let view = library::build_library_view_with(
            &LibraryInput {
                platform: self.platform.as_ref(),
                layout: &self.layout,
                scan: &self.scan,
                filter_enabled: self.settings.library_filter_enabled,
            },
            &|target| Some(self.target_invalid(target)),
        );
        self.invalid_by_target.clear();
        for item in &view {
            if let Some(id) = &item.id {
                self.invalid_by_target.insert(id.clone(), item.invalid);
            }
        }
        self.library = view;
        self.search_cache = search_ui::new_index_cache(self.library.len());
    }

    /// 搜索（4.5）：结果盖在当前分页上，最多 50 条。
    fn handle_query(&mut self, query: &str) {
        let hits = search_ui::search_with_limit(
            &self.library,
            &mut self.search_cache,
            query,
            self.platform.as_ref(),
        );
        self.hits_library_index = hits;
        // 先把命中项的静态信息取出来（含图标键），再统一走可变的图标请求
        struct Pending {
            name: String,
            invalid: bool,
            tool: &'static str,
            key: IconKey,
            target: Target,
        }
        let mut pendings = Vec::with_capacity(self.hits_library_index.len());
        for &lib in &self.hits_library_index {
            let Some(item) = self.library.get(lib) else {
                continue;
            };
            pendings.push(Pending {
                name: item.name.clone(),
                invalid: item.invalid,
                tool: tool_slug(&item.target),
                key: icon_key_for(&item.target, self.phys_icon_size()),
                target: item.target.clone(),
            });
        }
        let mut models = Vec::with_capacity(pendings.len());
        for (position, p) in pendings.into_iter().enumerate() {
            let (icon, has_icon) = self.icon_or_request(&p.key, Some(p.target));
            models.push(SearchHit {
                // 结果在列表里的位置。界面高亮、上下键、回车启动都按它对齐，
                // 与 hits_library_index 的下标是同一个数；应用库里的下标只在 Rust 侧用
                index: position as i32,
                name: p.name.into(),
                icon,
                has_icon,
                tool: p.tool.into(),
                invalid: p.invalid,
            });
        }
        self.hits_model.set_vec(models);
        self.with_app(|app| app.set_search_selected(0));
    }

    /// 启动一个应用库条目（搜索覆盖层用），启动后面板隐藏。
    fn run_library_item(&mut self, lib: usize) {
        let Some(item) = self.library.get(lib) else {
            return;
        };
        let target = item.target.clone();
        let platform = Arc::clone(&self.platform);
        let request = launch_request(&target, None);
        let app_weak = self.app.clone();
        let platform_hide = Arc::clone(&self.platform);
        let store = self.store.clone();
        std::thread::spawn(move || match platform.launch(&request) {
            Ok(()) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = app_weak.upgrade() {
                        crate::panel::hide(&app, platform_hide.as_ref(), &store, "启动条目");
                    }
                });
            }
            Err(error) => eprintln!("[启动] 失败：{error}"),
        });
    }

    /// 同一条目的重复点击是否该吞掉：400 毫秒内（[`DOUBLE_CLICK_DEBOUNCE`]）
    /// 对同一个键的第二次点击是双击的第二次，返回 true。每次点击都刷新记录，
    /// 连续快击同一条目只放行第一次；不同条目互不影响。
    fn is_repeat_click(&mut self, key: &str) -> bool {
        let now = Instant::now();
        let repeat = self.last_click.as_ref().is_some_and(|(last, at)| {
            last == key && now.duration_since(*at) < DOUBLE_CLICK_DEBOUNCE
        });
        self.last_click = Some((key.to_owned(), now));
        repeat
    }

    /// 启动布局条目（网格点击）。`admin` 覆盖显示设置里的提权标志。
    fn run_entry(&mut self, entry_id: &str, admin: Option<bool>) {
        if let Some(tool) = actions::system_tool_of(entry_id) {
            self.run_tool(tool);
            return;
        }
        let Some(target) = find_target(&self.layout, entry_id) else {
            return;
        };
        // 双击的第二次：取到目标之后、起线程之前吞掉
        if self.is_repeat_click(&format!("entry:{entry_id}")) {
            return;
        }
        let platform = Arc::clone(&self.platform);
        let request = launch_request(&target, admin);
        let app_weak = self.app.clone();
        let platform_hide = Arc::clone(&self.platform);
        let store = self.store.clone();
        std::thread::spawn(move || match platform.launch(&request) {
            Ok(()) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = app_weak.upgrade() {
                        crate::panel::hide(&app, platform_hide.as_ref(), &store, "启动条目");
                    }
                });
            }
            Err(error) => eprintln!("[启动] 失败：{error}"),
        });
    }

    /// 执行系统工具（后台线程；确认框已在此前处理）。
    fn run_tool(&mut self, tool: SystemTool) {
        if menus::tool_needs_confirmation(tool) {
            self.confirm_ctx = Some(tool);
            self.with_app(|app| {
                app.set_confirm_title(tool.display_name().into());
                app.set_confirm_message(
                    format!("确定要执行「{}」吗？", tool.display_name()).into(),
                );
                app.invoke_show_confirm();
            });
            return;
        }
        let platform = Arc::clone(&self.platform);
        std::thread::spawn(move || {
            if let Err(error) = platform.run_system_tool(tool) {
                eprintln!("[系统工具] {tool:?} 执行失败：{error}");
            }
        });
    }

    /// 保存布局（同步面板项后原子写回）。失败只记日志，不中断界面。
    fn persist(&mut self) {
        if let Err(error) =
            actions::persist_layout(&mut self.layout, &self.settings, &self.config_dir)
        {
            eprintln!("[保存] 布局写入失败：{error}");
        }
    }

    /// 后台扫描应用库；打开面板或添加窗口时也会触发刷新。
    /// 失效判定随扫描一起在后台线程算好（见 [`scan_with_invalid`]），主线程只查表。
    fn spawn_scan(&mut self) {
        if self.scanning {
            self.scan_again = true;
            return;
        }
        self.scanning = true;
        self.scan_again = false;
        // 布局里还没有解析快照的快捷方式（旧配置、拖入、选择文件、重新定位）：
        // 在主线程收集路径，交给后台线程逐条解析，回主线程写回
        let missing = library::missing_lnk_paths(&self.layout);
        let platform = Arc::clone(&self.platform);
        std::thread::spawn(move || {
            let result = scan_with_invalid(platform.as_ref());
            let patches: Vec<(PathBuf, Option<model::ResolvedShortcut>)> = missing
                .into_iter()
                .map(|path| {
                    let resolved = platform
                        .shortcut_info(&path)
                        .ok()
                        .flatten()
                        .map(|info| info.into_resolved());
                    (path, resolved)
                })
                .collect();
            let _ = slint::invoke_from_event_loop(move || {
                dispatch(|st| {
                    st.scanning = false;
                    match result {
                        Ok((scan, table)) => {
                            eprintln!(
                                "[扫描] 应用库 {} 条（{}）",
                                scan.len(),
                                summarize_sources(&scan)
                            );
                            st.scan_invalid = table;
                            if library::apply_resolved_patches(&mut st.layout, &patches) {
                                st.persist();
                            }
                            st.apply_scan(scan);
                        }
                        Err(error) => eprintln!("[扫描] 应用库扫描失败：{error}"),
                    }
                    if st.scan_again {
                        st.scan_again = false;
                        st.spawn_scan();
                    }
                });
            });
        });
    }

    /// 拖入/选择文件/重新定位得到的新快捷方式没有解析快照时，触发后台补全。
    fn complete_lnk_async(&mut self) {
        if !library::missing_lnk_paths(&self.layout).is_empty() {
            self.spawn_scan();
        }
    }

    /// 打开添加窗口时先显示缓存再后台刷新（方案 6.3）。
    fn refresh_library_async(&mut self) {
        self.refresh_rows();
        self.spawn_scan();
    }

    /// 右键条目：设置菜单上下文（app.slint 同步弹出原生菜单）。
    fn prepare_entry_menu(&mut self, entry_id: String) {
        let options = if let Some(tool) = actions::system_tool_of(&entry_id) {
            let _ = tool;
            menus::EntryMenuOptions {
                can_admin: false,
                has_path: false,
                can_props: false,
            }
        } else {
            find_target(&self.layout, &entry_id)
                .map(|t| menus::entry_menu_options(&t))
                .unwrap_or(menus::EntryMenuOptions {
                    can_admin: false,
                    has_path: false,
                    can_props: false,
                })
        };
        let checked_admin = find_target(&self.layout, &entry_id)
            .and_then(|t| t.display().map(|d| d.run_as_admin))
            .unwrap_or(false);
        let invalid = self
            .layout
            .entries
            .get(&entry_id)
            .and_then(|e| self.invalid_by_target.get(&e.target))
            .copied()
            .unwrap_or(false);
        self.menu_ctx = MenuCtx::Entry(entry_id);
        self.with_app(|app| {
            app.set_menu_can_admin(options.can_admin);
            app.set_menu_checked_admin(checked_admin);
            app.set_menu_invalid(invalid);
            app.set_menu_has_path(options.has_path);
            app.set_menu_can_props(options.can_props);
        });
    }

    /// 右键标签。
    fn prepare_tab_menu(&mut self, index: usize) {
        let is_system = index == 0;
        self.menu_ctx = MenuCtx::Tab(index);
        self.sync_tab_menu_model(is_system);
    }

    /// 菜单动作分派（4.7 + 分页空白处/标签扩展项）。
    ///
    /// 分页空白处的菜单最先匹配、不看上下文：它由界面侧直接弹出，`menu_ctx` 可能还停在
    /// 上一次右键的条目或标签上。
    fn menu_action(&mut self, act: i32) {
        match menus::blank_menu_action(act) {
            Some(BlankMenuAction::OpenAddWindow) => return self.open_add_window(),
            Some(BlankMenuAction::SortByName) => return self.sort_current_tab(),
            Some(BlankMenuAction::NewTab) => return self.create_tab(),
            Some(BlankMenuAction::Quit) => {
                // 走 run 的正常出口：运行中标记与单实例锁都会收拾好
                let _ = slint::quit_event_loop();
                return;
            }
            None => {}
        }
        // 系统工具标签菜单的 15 个勾选项同样不看 menu_ctx（编号段独立，点哪项切哪项）
        if let Some(tool) = menus::tool_menu_action(act) {
            let on = !self.settings.is_tool_enabled(tool);
            self.set_tool_enabled_setting(tool, on);
            return;
        }
        match self.menu_ctx.clone() {
            MenuCtx::Entry(entry_id) => self.entry_menu_action(&entry_id, act),
            MenuCtx::Tab(index) => self.tab_menu_action(index, act),
            MenuCtx::Blank => match act {
                action::OPEN_ADD_WINDOW => self.open_add_window(),
                action::SORT_BY_NAME => self.sort_current_tab(),
                action::NEW_TAB => self.create_tab(),
                _ => {}
            },
        }
    }

    /// 新建一个分页并切过去。
    fn create_tab(&mut self) {
        let id = layout_ops::create_tab(&mut self.layout, &mut self.ids);
        self.current = TabRef::Tab(id);
        self.persist();
        self.refresh_tabs();
        self.refresh_rows();
    }

    fn entry_menu_action(&mut self, entry_id: &str, act: i32) {
        match act {
            action::OPEN => {
                if let Some(tool) = actions::system_tool_of(entry_id) {
                    self.run_tool(tool);
                } else {
                    self.run_entry(entry_id, None);
                }
            }
            action::RUN_AS_ADMIN_ONCE => self.run_entry(entry_id, Some(true)),
            action::TOGGLE_ALWAYS_ADMIN => {
                let Some(target) = find_target(&self.layout, entry_id) else {
                    return;
                };
                let mut display = target.display().cloned().unwrap_or_default();
                display.run_as_admin = !display.run_as_admin;
                let target_id = self.layout.entries.get(entry_id).map(|e| e.target.clone());
                if let Some(target_id) = target_id {
                    if actions::update_display(&mut self.layout, &target_id, display).is_ok() {
                        self.persist();
                    }
                }
            }
            action::RENAME => {
                if actions::system_tool_of(entry_id).is_some() {
                    return;
                }
                let name = find_target(&self.layout, entry_id)
                    .map(|t| t.display_name(None))
                    .unwrap_or_default();
                self.rename_ctx = Some(RenameCtx::Entry(entry_id.to_owned()));
                self.with_app(|app| {
                    app.set_rename_title("重命名条目".into());
                    app.set_rename_value(name.into());
                    app.invoke_show_rename();
                });
            }
            action::CHANGE_ICON => {
                let Some(target) = self.editable_target(entry_id) else {
                    return;
                };
                let picked =
                    self.pick_file_popup("图标|*.png;*.ico;*.bmp;*.jpg;*.jpeg|所有文件|*.*");
                if let Ok(Some(path)) = picked {
                    let Some(target_id) =
                        self.layout.entries.get(entry_id).map(|e| e.target.clone())
                    else {
                        return;
                    };
                    let mut display = target.display().cloned().unwrap_or_default();
                    display.icon = Some(path.to_string_lossy().into_owned());
                    if actions::update_display(&mut self.layout, &target_id, display).is_ok() {
                        self.persist();
                        self.refresh_rows();
                    }
                }
            }
            action::OPEN_LOCATION => {
                let Some(target) = find_target(&self.layout, entry_id) else {
                    return;
                };
                if !matches!(
                    target,
                    Target::Lnk { .. } | Target::File { .. } | Target::Folder { .. }
                ) {
                    return;
                }
                // Platform 没有专门的"打开所在位置"，用 explorer /select 经 launch 走系统。
                // Windows 目录不一定在 C 盘，路径从系统环境变量取（只读环境变量，留在界面线程）
                let Some(explorer) = actions::explorer_path() else {
                    eprintln!("[打开位置] 取不到 Windows 目录（SystemRoot），无法打开所在位置");
                    return;
                };
                let opener = Target::File {
                    path: explorer.to_string_lossy().into_owned(),
                    display: Display::default(),
                };
                let platform = Arc::clone(&self.platform);
                // 解析快捷方式要碰 COM 与磁盘，不能在持借用的界面线程里做，放进后台线程
                std::thread::spawn(move || {
                    // 快捷方式穿透到目标本体；解析失败、目标为空或目标不存在时留在快捷方式自己
                    let Some(path) =
                        icondock_core::library::location_to_reveal(&target, platform.as_ref())
                    else {
                        return;
                    };
                    let request = LaunchRequest {
                        target: opener,
                        run_as_admin: false,
                        args: Some(format!("/select,\"{}\"", path.display())),
                        working_dir: None,
                    };
                    if let Err(error) = platform.launch(&request) {
                        eprintln!("[打开位置] 失败：{error}");
                    }
                });
            }
            action::PROPERTIES => self.open_properties(entry_id),
            action::SORT_BY_NAME => self.sort_current_tab(),
            action::REMOVE_FROM_TAB => {
                if layout_ops::remove_entry(&mut self.layout, entry_id).is_ok() {
                    self.persist();
                    self.refresh_rows();
                }
            }
            action::RELOCATE => {
                if self.editable_target(entry_id).is_none() {
                    return;
                }
                let picked = self.pick_file_popup("程序|*.exe;*.lnk|所有文件|*.*");
                if let Ok(Some(path)) = picked {
                    // 选中的文件按类型归类：.lnk 是快捷方式，其余是文件，不能一律当成快捷方式
                    let Some(new_target) = actions::target_from_dropped(&path, path.is_dir())
                    else {
                        return;
                    };
                    if layout_ops::relocate_entry(
                        &mut self.layout,
                        entry_id,
                        &new_target,
                        &mut self.ids,
                    )
                    .is_ok()
                    {
                        self.persist();
                        self.rebuild_library();
                        self.refresh_rows();
                        self.complete_lnk_async();
                    }
                }
            }
            action::OPEN_ADD_WINDOW => self.open_add_window(),
            _ => {}
        }
    }

    /// 取有显示设置的条目目标（改图标、重新定位共用前置检查）。
    fn editable_target(&self, entry_id: &str) -> Option<Target> {
        let target = find_target(&self.layout, entry_id)?;
        target.display().is_some().then(|| target.clone())
    }

    /// 在弹窗计数保护下弹出文件选择框，避免选文件期间面板触发失焦隐藏。
    fn pick_file_popup(
        &self,
        filter: &str,
    ) -> icondock_core::platform::PlatformResult<Option<PathBuf>> {
        self.popups.push();
        let picked = self.platform.pick_file(filter);
        self.popups.pop();
        picked
    }

    fn tab_menu_action(&mut self, index: usize, act: i32) {
        // 新建分页与添加窗口不需要目标标签 id，系统工具标签（下标 0 无 tab_id）右键菜单里也有这两项
        if act == action::NEW_TAB {
            return self.create_tab();
        }
        if act == action::OPEN_ADD_WINDOW {
            return self.open_add_window();
        }
        let Some(tab_id) = self.tab_id_at(index) else {
            return;
        };
        match act {
            action::TAB_RENAME => {
                let Some(name) = self.layout.find_tab(&tab_id).map(|t| t.name.clone()) else {
                    return;
                };
                self.rename_ctx = Some(RenameCtx::Tab(tab_id));
                self.with_app(|app| {
                    app.set_rename_title("重命名分页".into());
                    app.set_rename_value(name.into());
                    app.invoke_show_rename();
                });
            }
            action::TAB_DELETE if layout_ops::delete_tab(&mut self.layout, &tab_id).is_ok() => {
                self.current = TabRef::System;
                self.persist();
                self.refresh_tabs();
                self.refresh_rows();
            }
            _ => {}
        }
    }

    fn tab_id_at(&self, index: usize) -> Option<String> {
        if index == 0 {
            return None; // 系统工具分页固定，不可操作
        }
        self.layout.tabs.get(index - 1).map(|t| t.id.clone())
    }

    fn sort_current_tab(&mut self) {
        let Some(tab_id) = self.current_tab_id().map(str::to_owned) else {
            return; // 系统工具分页固定顺序
        };
        if layout_ops::sort_tab_by_name(
            &mut self.layout,
            &tab_id,
            &self.scanned_names,
            self.platform.as_ref(),
        )
        .is_ok()
        {
            self.persist();
            self.refresh_rows();
        }
    }

    /// 应用重命名框的结果。
    fn apply_rename(&mut self, value: String) {
        let Some(ctx) = self.rename_ctx.take() else {
            return;
        };
        self.with_app(|app| app.invoke_close_rename());
        let name = value.trim().to_owned();
        if name.is_empty() {
            return;
        }
        match ctx {
            RenameCtx::Tab(tab_id) => {
                if layout_ops::rename_tab(&mut self.layout, &tab_id, name).is_ok() {
                    self.persist();
                    self.refresh_tabs();
                }
            }
            RenameCtx::Entry(entry_id) => {
                let Some(target_id) = self.layout.entries.get(&entry_id).map(|e| e.target.clone())
                else {
                    return;
                };
                let mut display = find_target(&self.layout, &entry_id)
                    .and_then(|t| t.display().cloned())
                    .unwrap_or_default();
                display.name = Some(name);
                if actions::update_display(&mut self.layout, &target_id, display).is_ok() {
                    self.persist();
                    self.rebuild_library();
                    self.refresh_rows();
                    self.refresh_add_rows();
                }
            }
        }
    }

    /// 确认框的"确定"：执行挂起的系统工具。
    fn confirm_accepted(&mut self) {
        let Some(tool) = self.confirm_ctx.take() else {
            return;
        };
        self.with_app(|app| app.invoke_close_confirm());
        let platform = Arc::clone(&self.platform);
        std::thread::spawn(move || {
            if let Err(error) = platform.run_system_tool(tool) {
                eprintln!("[系统工具] {tool:?} 执行失败：{error}");
            }
        });
    }

    fn confirm_cancelled(&mut self) {
        self.confirm_ctx = None;
        self.with_app(|app| app.invoke_close_confirm());
    }

    /// 拖动中更新落点与指示线。
    fn entry_drag_move(&mut self, _entry_id: &str, x: f32, y: f32) {
        self.last_drop = grid::drop_index(
            x,
            y,
            self.cols,
            self.current_item_count(),
            self.layout.panel.icon_size,
        );
        let (ix, iy) =
            grid::indicator_position(self.last_drop, self.cols, self.layout.panel.icon_size);
        self.with_app(|app| {
            app.set_drag_indicator_visible(true);
            app.set_drag_indicator_x(ix);
            app.set_drag_indicator_y(iy);
            app.set_drag_indicator_index(self.last_drop as i32);
        });
    }

    /// 提交拖动落点。
    fn entry_drop(&mut self, entry_id: &str) {
        let Some(tab_id) = self.current_tab_id().map(str::to_owned) else {
            // 系统工具分页：设置里的 enabled_tools 顺序就是显示顺序，拖动改它。
            // 落点下标 last_drop 与普通分页同源（entry_drag_move 用 grid::drop_index
            // 算出），move_tool 与 move_entry 同为"先移除再插入"的落点语义
            if let Some(tool) = actions::system_tool_of(entry_id) {
                if self.settings.move_tool(tool, self.last_drop) {
                    self.persist_settings();
                }
            }
            self.refresh_rows();
            return;
        };
        let index = self.last_drop;
        if layout_ops::move_entry(&mut self.layout, entry_id, &tab_id, index).is_ok() {
            self.persist();
        }
        self.refresh_rows();
    }

    fn current_item_count(&self) -> usize {
        match &self.current {
            TabRef::System => actions::enabled_tools(&self.settings).len(),
            TabRef::Tab(id) => self
                .layout
                .find_tab(id)
                .map(|t| t.entries.len())
                .unwrap_or(0),
        }
    }

    /// 切换分页。
    fn select_tab(&mut self, index: usize) {
        self.current = if index == 0 {
            TabRef::System
        } else {
            match self.tab_id_at(index) {
                Some(id) => TabRef::Tab(id),
                None => TabRef::System,
            }
        };
        self.with_app(|app| app.set_current_tab(index as i32));
        self.refresh_rows();
    }

    /// 外部拖入（资源管理器 → 面板，方案 4.4 / 7.4）。
    fn accept_drop(&mut self, path: PathBuf) {
        let is_dir = path.is_dir();
        let Some(target) = actions::target_from_dropped(&path, is_dir) else {
            return;
        };
        let tab_id = match self.current_tab_id().map(str::to_owned) {
            Some(id) => id,
            None => actions::ensure_user_tab(&mut self.layout, &mut self.ids),
        };
        if layout_ops::add_target_to_tab(&mut self.layout, &tab_id, &target, &mut self.ids).is_ok()
        {
            self.persist();
            self.rebuild_library();
            self.refresh_rows();
            self.complete_lnk_async();
        }
    }

    /// 面板刚显示（panel::show 末尾钩子）：清弹出物计数、清搜索、按当前几何刷新行。
    fn panel_shown(&mut self) {
        // 先刷新一次外观：跟随系统时这里重读系统深浅偏好（拍板 Q4），
        // 系统切换之后不用重启，唤出面板就是新亮暗
        self.apply_look();
        // 计数清零后要给仍然开着的添加/属性窗口补回名额，
        // 否则它们关闭时 pop 会把计数打到 0 以下，面板会在失焦时误隐藏。
        self.popups.reset();
        for _ in 0..(self.add_open() as u32 + u32::from(self.props_ctx.is_some())) {
            self.popups.push();
        }
        self.confirm_ctx = None;
        self.rename_ctx = None;
        // 读一次窗口几何：缩放与宽度可能变了
        let geometry = self.with_app(|app| {
            let window = app.window();
            let scale = crate::geometry::effective_scale(f64::from(window.scale_factor()));
            let logical_w = f64::from(window.size().width) / scale.max(0.1);
            (scale as f32, logical_w as f32)
        });
        if let Some((scale, logical_w)) = geometry {
            self.window_scale = scale;
            let sidebar = if self.layout.panel.tab_bar == icondock_core::model::TabBarPos::Left {
                grid::TAB_BAR_W
            } else {
                0.0
            };
            self.content_width = (logical_w - sidebar).max(120.0);
        }
        self.refresh_rows();
    }

    /// Esc 分层（确认框 > 重命名框 > 搜索 > 收起搜索栏 > 隐藏面板）。返回 true 表示已消费。
    fn handle_esc(&mut self) -> bool {
        if self.confirm_ctx.is_some() {
            self.confirm_cancelled();
            return true;
        }
        if self.rename_ctx.is_some() {
            self.rename_ctx = None;
            self.with_app(|app| app.invoke_close_rename());
            return true;
        }
        let query = self
            .with_app(|app| app.get_search_query())
            .unwrap_or_default();
        if !query.is_empty() {
            self.clear_search();
            return true;
        }
        // 内容已空但搜索入口还展开着：先收它，不往下走（否则面板直接被隐藏）
        if self.with_app(|app| app.get_search_open()).unwrap_or(false) {
            self.with_app(|app| app.set_search_open(false));
            return true;
        }
        false
    }

    /// 设置覆盖层里的改动落到这里：更新模型、应用外观、写盘；失败的系统调用
    /// 会把界面上的开关拨回实际状态。
    fn persist_settings(&self) {
        if let Err(error) = storage::save_settings(&self.config_dir, &self.settings) {
            eprintln!("[设置] 设置保存失败：{error}");
        }
    }

    fn set_theme_setting(&mut self, index: i32) {
        self.settings.theme = match index {
            1 => icondock_core::model::Theme::Light,
            2 => icondock_core::model::Theme::Dark,
            _ => icondock_core::model::Theme::System,
        };
        self.apply_look();
        self.persist_settings();
        // 选中态写回按设置算出的规范索引（与 attach 同一套算法），不是界面传来的
        // 原始 index：芯片的选中态是只读比较，属性不回写就停在旧的选择上
        let index = theme_index(self.settings.theme);
        self.with_app(|app| app.set_settings_theme(index));
    }

    /// 配色家族改动：切家族沿用现有"改设置 → 应用外观 → 写盘"模式（拍板 Q1：
    /// 家族只选一套，亮暗由主题行的三段控件决定）。四张色卡在 apply_look 里重建。
    fn set_color_family_setting(&mut self, index: i32) {
        let all = model::ColorFamily::ALL;
        let index = (index.max(0) as usize).min(all.len() - 1);
        self.settings.color_family = all[index];
        self.apply_look();
        self.persist_settings();
        // 选中态写回实际生效家族在 ALL 里的规范位置（与 attach 同一套算法），
        // 不是界面传来的原始 index：越界 clamp 之后两者会分叉
        let index = family_index(self.settings.color_family);
        self.with_app(|app| app.set_settings_color_family(index));
    }

    fn set_autostart_setting(&mut self, on: bool) {
        if let Err(error) = self.platform.set_autostart_enabled(on) {
            // 写注册表失败（权限等）时设置不落库，界面拨回原值
            eprintln!(
                "[设置] 开机自启{}失败：{error}",
                if on { "开启" } else { "取消" }
            );
        } else {
            self.settings.autostart = on;
            self.persist_settings();
        }
        let actual = self.settings.autostart;
        self.with_app(|app| app.set_settings_autostart(actual));
    }

    fn set_hide_icons_setting(&mut self, on: bool) {
        if let Err(error) = self.platform.set_desktop_icons_hidden(on) {
            eprintln!(
                "[设置] {}桌面图标失败：{error}",
                if on { "隐藏" } else { "恢复" }
            );
        } else {
            self.settings.hide_desktop_icons = on;
            self.persist_settings();
        }
        let actual = self.settings.hide_desktop_icons;
        self.with_app(|app| app.set_settings_hide_icons(actual));
    }

    /// 托盘图标开关：组件放下图标就没了，重新创建又出现。创建失败时设置不落库，
    /// 界面拨回原值
    fn set_tray_icon_setting(&mut self, shown: bool) {
        let applied = TRAY.with(|cell| {
            match cell.borrow_mut().as_mut() {
                Some(tray) => match tray.set_shown(shown) {
                    Ok(()) => true,
                    Err(error) => {
                        eprintln!(
                            "[设置] {}托盘图标失败：{error}",
                            if shown { "显示" } else { "隐藏" }
                        );
                        false
                    }
                },
                // 没装托盘图标（测试环境）：只改设置
                None => true,
            }
        });
        if applied {
            self.settings.tray_icon = shown;
            self.persist_settings();
        }
        let actual = self.settings.tray_icon;
        self.with_app(|app| app.set_settings_tray_icon(actual));
    }

    /// 图标档位改动：先同步进布局的面板项再应用外观（apply_look 读 layout.panel），
    /// 然后重建行模型——列数随档位变，IconKey 里的尺寸也变了，图标按新档位重新提取。
    fn set_icon_size_setting(&mut self, size: i32) {
        let size = model::nearest_icon_size(size);
        if self.settings.icon_size == size {
            return;
        }
        self.settings.icon_size = size;
        self.settings.sync_panel(&mut self.layout.panel);
        self.apply_look();
        self.refresh_rows();
        self.persist_settings();
    }

    /// 标签右键菜单模型：系统工具标签给「添加/新建分页/分隔线 + 15 个工具勾选项」，
    /// 普通标签给原有五项（重命名/删除/分隔线/添加/新建分页）。
    fn sync_tab_menu_model(&self, is_system: bool) {
        let item = |title: &str, action: i32| MenuEntry {
            title: title.into(),
            action,
            enabled: true,
            checked: false,
            line: false,
        };
        let line = || MenuEntry {
            title: "".into(),
            action: 0,
            enabled: false,
            checked: false,
            line: true,
        };
        let mut rows = Vec::new();
        if is_system {
            rows.push(item("添加", action::OPEN_ADD_WINDOW));
            rows.push(item("新建分页", action::NEW_TAB));
            rows.push(line());
        } else {
            rows.push(item("重命名", action::TAB_RENAME));
            rows.push(item("删除", action::TAB_DELETE));
            rows.push(line());
            rows.push(item("添加", action::OPEN_ADD_WINDOW));
            rows.push(item("新建分页", action::NEW_TAB));
        }
        if is_system {
            rows.extend(
                SystemTool::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, tool)| MenuEntry {
                        title: tool.display_name().into(),
                        action: action::TOOL_TOGGLE_FIRST + i as i32,
                        enabled: true,
                        checked: self.settings.is_tool_enabled(*tool),
                        line: false,
                    }),
            );
        }
        self.tab_menu_model.set_vec(rows);
    }

    /// 勾选/取消一个系统工具：立即保存并刷新网格与菜单模型（系统工具分页的内容就是勾选集）。
    fn set_tool_enabled_setting(&mut self, tool: SystemTool, on: bool) {
        if self.settings.is_tool_enabled(tool) == on {
            return;
        }
        self.settings.set_tool_enabled(tool, on);
        self.persist_settings();
        self.refresh_rows();
        self.sync_tab_menu_model(matches!(self.menu_ctx, MenuCtx::Tab(0)));
    }

    // ---- 设置项：全局热键（2026-12-25 拍板）----

    /// 点"更改"进录制态：屏蔽当前热键的唤出，按键交给气泡里的捕获域。
    fn start_hotkey_recording(&mut self) {
        self.hotkey_waited_main = false;
        with_hotkey_handle(|handle| handle.set_recording(true));
        // 上一次的失败提示在录制期间收掉，录制结果出来再给新的
        self.with_app(|app| {
            app.set_settings_hotkey_recording(true);
            app.set_settings_hotkey_status("".into());
        });
        // 录制期间气泡被点外面直接关掉时，关闭这件事感知不到；
        // 超时把录制态收回来，热键最多被吞这么久
        self.hotkey_record_timer.start(
            slint::TimerMode::SingleShot,
            HOTKEY_RECORDING_TIMEOUT,
            || {
                dispatch(|st| st.stop_hotkey_recording());
            },
        );
    }

    /// 退出录制态：旧绑定原样保留，状态行按当前注册情况复位。
    fn stop_hotkey_recording(&mut self) {
        self.hotkey_waited_main = false;
        self.hotkey_record_timer.stop();
        with_hotkey_handle(|handle| handle.set_recording(false));
        let registered = hotkey_registered();
        let status = if registered {
            ""
        } else {
            "热键未注册，可能被其他程序占用"
        };
        self.with_app(|app| {
            app.set_settings_hotkey_recording(false);
            app.set_settings_hotkey_status(status.into());
        });
    }

    /// 录制态收到一个按键，按拍板规则归一后处理。
    fn hotkey_captured(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) {
        match hotkey::capture(text, ctrl, alt, shift, win) {
            CaptureOutcome::Cancel => self.stop_hotkey_recording(),
            CaptureOutcome::Waiting => self.hotkey_waited_main = false,
            CaptureOutcome::Unusable => {
                self.hotkey_waited_main = true;
                self.with_app(|app| app.set_settings_hotkey_status("此键无法使用".into()));
            }
            CaptureOutcome::NeedModifier => {
                self.hotkey_waited_main = true;
                self.with_app(|app| {
                    app.set_settings_hotkey_status("此键需要搭配 Ctrl、Alt、Shift 或 Win".into())
                });
            }
            CaptureOutcome::Combination(cfg) => {
                eprintln!("[热键] 录到组合 {}", cfg.to_display());
                self.apply_hotkey_setting(cfg);
            }
        }
    }

    /// 录制态松开一个键。纯 Win 按下再直接松开（没等到主键）时提示不可用、
    /// 停留录制态（拍板：录到不可注册的键要给提示）。
    fn hotkey_released(&mut self, text: &str) {
        if !hotkey::is_meta_release(text) || self.hotkey_waited_main {
            return;
        }
        let recording = hotkey_recording_active();
        if recording {
            self.with_app(|app| app.set_settings_hotkey_status("此键无法使用".into()));
        }
    }

    /// 设置气泡（重新）打开时同步一次录制态：点外面自动关掉气泡的那条路感知不到
    /// 关闭，残留的录制标志会一直吞热键；重开气泡就是明确的"录制已结束"信号。
    /// 只收标志与界面录制态，不动状态行——上面可能还留着上次换绑失败的红字。
    fn sync_hotkey_recording_on_open(&mut self) {
        if !hotkey_recording_active() {
            return;
        }
        self.hotkey_waited_main = false;
        self.hotkey_record_timer.stop();
        with_hotkey_handle(|handle| handle.set_recording(false));
        self.with_app(|app| app.set_settings_hotkey_recording(false));
    }

    /// 录到新组合后试注册：成功落库并更新显示；失败回退旧键并红字提示（第一轮拍板）。
    /// 先统一收掉录制态（清吞热键标志、停超时兜底），再按结果覆写提示与显示——
    /// 否则录制标志会残留到 15 秒超时，刚录上的新键也一直被吞。
    fn apply_hotkey_setting(&mut self, cfg: model::Hotkey) {
        self.stop_hotkey_recording();
        let outcome = with_hotkey_handle_mut(|handle| handle.rebind(&cfg));
        match outcome {
            Some(Ok(())) => {
                self.settings.hotkey = cfg.clone();
                self.persist_settings();
                let display = cfg.to_display();
                self.with_app(|app| {
                    app.set_settings_hotkey_display(display.into());
                    app.set_settings_hotkey_status("".into());
                });
            }
            Some(Err(_)) => {
                // 回退已在 rebind 里做完，这里只负责把结果讲给用户；
                // 红字保持到下一次进录制或换绑成功，不会被超时清掉
                self.with_app(|app| {
                    app.set_settings_hotkey_status("注册失败，已保留原热键".into());
                });
            }
            // 句柄还没装好（早于 install 的防御路径）：上面已经收完录制态
            None => {}
        }
    }

    fn clear_search(&mut self) {
        self.hits_library_index.clear();
        self.hits_model.set_vec(Vec::new());
        self.with_app(|app| {
            app.set_search_query("".into());
            app.set_search_selected(0);
        });
    }

    // ---- 添加窗口（方案 4.4） ----

    /// 打开添加窗口：先显示缓存再后台刷新（方案 6.3），面板靠计数不失焦。
    fn open_add_window(&mut self) {
        if self.add_open() {
            return;
        }
        self.popups.push();
        self.add_view.selected.clear();
        self.add_view.anchor = 0;
        self.add_rows_model.set_vec(Vec::new());
        let _ = self.add.show();
        // 不占任务栏按钮（2026-12-24 拍板）
        let _ = icondock_platform::set_tool_window(crate::panel::hwnd_of(self.add.window()));
        self.add.invoke_focus_search();
        self.refresh_add_rows();
        self.refresh_library_async();
    }

    fn close_add_window(&mut self) {
        if !self.add_open() {
            return;
        }
        let _ = self.add.hide();
        self.popups.pop();
        self.add_view.query.clear();
        self.add_view.selected.clear();
        self.add_shown.clear();
    }

    fn add_open(&self) -> bool {
        self.add.window().is_visible()
    }

    /// 添加窗口的筛选：core 的 `filter_items` 负责类型与开关，名称匹配复用搜索索引。
    fn add_filtered_indices(&self) -> Vec<usize> {
        let query = LibraryQuery {
            type_filter: self.add_view.type_filter,
            only_not_in_tabs: self.add_view.only_new,
            ..Default::default()
        };
        // filter_items 保持原顺序：与 library 双指针对齐还原下标，不需要额外 trait
        let kept = library::filter_items(&self.library, &query);
        let mut kept_iter = kept.iter();
        let mut next = kept_iter.next();
        let empty_query = self.add_view.query.trim().is_empty();
        let mut out = Vec::new();
        for (i, item) in self.library.iter().enumerate() {
            match next {
                Some(&k) if std::ptr::eq(k, item) => {
                    next = kept_iter.next();
                }
                _ => continue,
            }
            if !empty_query {
                let slot = &self.search_cache[i];
                let hit = match slot {
                    Some(index) => index.matches(&self.add_view.query),
                    None => NameIndex::new(&item.name).matches(&self.add_view.query),
                };
                if !hit {
                    continue;
                }
            }
            out.push(i);
        }
        out
    }

    fn refresh_add_rows(&mut self) {
        if !self.add_open() {
            return;
        }
        self.add.set_scanning(self.scanning);
        let indices = self.add_filtered_indices();
        self.add_shown = indices.clone();
        // 先把命中项的静态信息取出来，再统一走可变的图标请求（与搜索覆盖层同法）
        struct Pending {
            name: String,
            type_label: &'static str,
            selected: bool,
            in_tabs: bool,
            invalid: bool,
            tool: &'static str,
            key: IconKey,
            target: Target,
        }
        let mut pendings = Vec::with_capacity(indices.len());
        for &lib in &indices {
            let Some(item) = self.library.get(lib) else {
                continue;
            };
            pendings.push(Pending {
                name: item.name.clone(),
                type_label: type_name(&item.target),
                selected: self.add_view.selected.contains(&lib),
                in_tabs: item.in_tabs,
                invalid: item.invalid,
                tool: tool_slug(&item.target),
                key: icon_key_for(&item.target, self.phys_icon_size()),
                target: item.target.clone(),
            });
        }
        let mut rows_src: Vec<AddRow> = Vec::new();
        self.add_identity_cells.clear();
        let cols = grid::ADD_ROW_CELLS;
        for (i, pending) in pendings.into_iter().enumerate() {
            let r = i / cols;
            let identity = pending.key.identity.clone();
            let (icon, has_icon) = self.icon_or_request(&pending.key, Some(pending.target));
            let entry = crate::AddItem {
                // 在筛选结果里的位置：点击时逻辑侧拿它去查 add_shown。
                // 没有筛选时它恰好等于应用库下标，所以填错时平时看不出来
                index: i as i32,
                name: pending.name.into(),
                icon,
                has_icon,
                tool: pending.tool.into(),
                type_name: pending.type_label.into(),
                selected: pending.selected,
                in_tabs: pending.in_tabs,
                invalid: pending.invalid,
            };
            if rows_src.len() <= r {
                rows_src.resize(
                    r + 1,
                    AddRow {
                        cells: ModelRc::from(Rc::new(VecModel::from(Vec::new()))),
                    },
                );
            }
            rows_src[r] = append_cell(rows_src[r].clone(), entry);
            if !identity.is_empty() {
                self.add_identity_cells
                    .entry(identity)
                    .or_default()
                    .push((r, rows_src[r].cells.row_count() - 1));
            }
        }
        self.add_rows_model.set_vec(rows_src);
        self.add
            .set_selected_count(self.add_view.selected.len() as i32);
        self.add.set_type_filter(self.add_view.type_filter as i32);
    }

    fn add_query_changed(&mut self, query: String) {
        self.add_view.query = query;
        self.refresh_add_rows();
    }

    fn add_type_filter(&mut self, filter: i32) {
        self.add_view.type_filter = match filter {
            1 => TypeFilter::App,
            2 => TypeFilter::Folder,
            3 => TypeFilter::File,
            4 => TypeFilter::Url,
            _ => TypeFilter::All,
        };
        self.refresh_add_rows();
    }

    fn add_only_new(&mut self, on: bool) {
        self.add_view.only_new = on;
        self.refresh_add_rows();
    }

    /// 单击条目：无修饰加入当前分页（窗口保持打开）；Ctrl 切换多选；Shift 范围选。
    fn add_item_clicked(&mut self, shown_index: usize, ctrl: bool, shift: bool) {
        if shown_index >= self.add_shown.len() {
            return;
        }
        let lib = self.add_shown[shown_index];
        if ctrl {
            if self.add_view.selected.contains(&lib) {
                self.add_view.selected.remove(&lib);
            } else {
                self.add_view.selected.insert(lib);
            }
            self.add_view.anchor = shown_index;
            self.refresh_add_rows();
            return;
        }
        if shift {
            let lo = shown_index.min(self.add_view.anchor);
            let hi = shown_index.max(self.add_view.anchor);
            let range_lo = self.add_shown[lo];
            let range_hi = self.add_shown[hi];
            let range = range_lo.min(range_hi)..=range_lo.max(range_hi);
            self.add_view.selected.extend(range);
            self.refresh_add_rows();
            return;
        }
        // 普通单击：加入当前分页。双击的第二次在这里吞掉，否则习惯性双击
        // 会加进两条重复条目
        let Some(item) = self.library.get(lib) else {
            return;
        };
        let target = item.target.clone();
        if self.is_repeat_click(&format!("add:{lib}")) {
            return;
        }
        self.add_target_to_tab_and_refresh(target);
    }

    fn add_selected_clicked(&mut self) {
        let selected: Vec<usize> = self.add_view.selected.iter().copied().collect();
        if selected.is_empty() {
            return;
        }
        for lib in selected {
            let Some(item) = self.library.get(lib) else {
                continue;
            };
            let target = item.target.clone();
            self.add_target_to_tab_and_refresh(target);
        }
        self.add_view.selected.clear();
        self.persist();
        self.rebuild_library();
        self.refresh_rows();
        self.refresh_add_rows();
    }

    /// 把一个目标加入当前用户分页（系统工具分页时落到第一个用户分页），保存并刷新。
    fn add_target_to_tab_and_refresh(&mut self, target: Target) {
        let tab_id = match self.current_tab_id().map(str::to_owned) {
            Some(id) => id,
            None => actions::ensure_user_tab(&mut self.layout, &mut self.ids),
        };
        if layout_ops::add_target_to_tab(&mut self.layout, &tab_id, &target, &mut self.ids).is_ok()
        {
            self.persist();
            self.rebuild_library();
            self.refresh_rows();
            self.refresh_add_rows();
        }
    }

    /// 对话框入口（选择文件/文件夹）。
    fn add_pick(&mut self, folder: bool) {
        self.popups.push();
        let picked = if folder {
            self.platform.pick_folder()
        } else {
            self.platform
                .pick_file("程序与快捷方式|*.exe;*.lnk|所有文件|*.*")
        };
        self.popups.pop();
        let Ok(Some(path)) = picked else {
            return;
        };
        let is_dir = path.is_dir();
        if let Some(target) = actions::target_from_dropped(&path, is_dir) {
            self.add_target_to_tab_and_refresh(target);
            self.complete_lnk_async();
        }
    }

    fn add_url(&mut self, url: String) {
        let url = url.trim().to_owned();
        if url.is_empty() || !url.contains("://") {
            return;
        }
        let target = Target::Url {
            url,
            display: Display::default(),
        };
        self.add_target_to_tab_and_refresh(target);
    }

    // ---- 属性窗口（方案 4.7） ----

    fn open_properties(&mut self, entry_id: &str) {
        if self.props_ctx.is_some() {
            return;
        }
        let Some(target) = find_target(&self.layout, entry_id) else {
            return;
        };
        let Some(display) = target.display().cloned() else {
            return; // 系统工具没有显示设置
        };
        let editable = matches!(target, Target::Lnk { .. } | Target::File { .. });
        let type_label = type_name(&target).to_owned();
        let path = match &target {
            Target::Lnk { path, .. } | Target::File { path, .. } | Target::Folder { path, .. } => {
                path.clone()
            }
            Target::Appx { aumid, .. } => aumid.clone(),
            Target::Url { url, .. } => url.clone(),
            Target::System { .. } => String::new(),
        };
        let title = target.display_name(None);
        let shown_name = display
            .name
            .clone()
            .unwrap_or_else(|| target.default_display_name());
        self.props_ctx = Some(entry_id.to_owned());
        self.popups.push();
        self.props.set_entry_name(title.into());
        self.props.set_type_name(type_label.into());
        self.props.set_name(shown_name.into());
        self.props.set_path(path.into());
        self.props.set_args(display.args.unwrap_or_default().into());
        self.props
            .set_working_dir(display.working_dir.unwrap_or_default().into());
        self.props.set_run_as_admin(display.run_as_admin);
        self.props.set_path_editable(editable);
        self.props.set_admin_editable(editable);
        let _ = self.props.show();
        // 不占任务栏按钮（2026-12-24 拍板）
        let _ = icondock_platform::set_tool_window(crate::panel::hwnd_of(self.props.window()));
    }

    fn close_properties(&mut self) {
        if self.props_ctx.take().is_some() {
            let _ = self.props.hide();
            self.popups.pop();
        }
    }

    /// 属性窗口"确定"：写回显示设置（名称、路径/参数/工作目录、提权），一处改全部分页生效。
    fn apply_properties(
        &mut self,
        name: String,
        path: String,
        args: String,
        working_dir: String,
        run_as_admin: bool,
    ) {
        let Some(entry_id) = self.props_ctx.clone() else {
            return;
        };
        self.close_properties();
        let Some(target_id) = self.layout.entries.get(&entry_id).map(|e| e.target.clone()) else {
            return;
        };
        let Some(target) = self.layout.targets.get(&target_id).cloned() else {
            return;
        };
        let editable = matches!(target, Target::Lnk { .. } | Target::File { .. });
        let name = name.trim().to_owned();
        let mut display = target.display().cloned().unwrap_or_default();
        display.name = if name.is_empty() { None } else { Some(name) };
        if editable {
            display.args = non_empty(args.trim());
            display.working_dir = non_empty(working_dir.trim());
            display.run_as_admin = run_as_admin;
        }
        if actions::update_display(&mut self.layout, &target_id, display).is_ok() {
            if editable {
                actions::update_target_path(&mut self.layout, &target_id, &path);
            }
            self.persist();
            self.rebuild_library();
            self.refresh_rows();
            self.complete_lnk_async();
        }
    }
}

/// 空串归一为 None（显示设置里 None 表示"用默认值"）。
fn non_empty(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

/// 添加行尾部追加一格（行内嵌套模型重建）。
fn append_cell(mut row: AddRow, entry: crate::AddItem) -> AddRow {
    let mut cells: Vec<crate::AddItem> = row.cells.iter().collect();
    cells.push(entry);
    row.cells = ModelRc::from(Rc::new(VecModel::from(cells)));
    row
}

/// 目标类型的中文显示名（添加窗口与属性窗口共用）。
fn type_name(target: &Target) -> &'static str {
    match library::entry_type(target) {
        Some(EntryType::App) => "应用",
        Some(EntryType::Folder) => "文件夹",
        Some(EntryType::File) => "文件",
        Some(EntryType::Url) => "网址",
        None => "",
    }
}

/// 主题在设置气泡三段控件里的规范索引（跟随系统 0、浅色 1、深色 2）。
/// attach 的初始写回与设置改动后的写回共用同一套换算，选中态才不会分叉
/// （settings_sync_tests 锁的就是这个）。
fn theme_index(theme: model::Theme) -> i32 {
    match theme {
        icondock_core::model::Theme::Light => 1,
        icondock_core::model::Theme::Dark => 2,
        icondock_core::model::Theme::System => 0,
    }
}

/// 配色家族在 [`model::ColorFamily::ALL`] 里的规范位置。查不到时回 0（防御，实际到不了）。
fn family_index(family: model::ColorFamily) -> i32 {
    model::ColorFamily::ALL
        .iter()
        .position(|candidate| *candidate == family)
        .unwrap_or(0) as i32
}

/// 在主线程状态上运行一段操作；面板未初始化（早于 attach）时为空操作。
fn dispatch<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut slot = cell.borrow_mut();
        slot.as_mut().map(f)
    })
}

/// `dispatch` 的不重入变体：状态借用被占着时不碰任何东西并返回 false。
/// 属性窗口与添加窗口的窗口关闭请求（Alt+F4）回调用它。这是防御性的：
/// 关闭请求经 winit 派发，winit 在回调执行期间把到达的事件缓冲起来、回调
/// 返回后才派发，所以它不会在借用期间到达。保留它是因为无害（借不到就拒绝
/// 关窗，窗口留着稍后再关）、与托盘唤出那处的 try_borrow_mut 写法对称，
/// 两条修复可以各自回退。真正会同步重入的只有绕过 winit 的自建窗口消息
/// （Slint 托盘、单实例监听），托盘那处已用不重入的借用兜住
fn dispatch_if_free(f: impl FnOnce(&mut UiState)) -> bool {
    STATE.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => {
            slot.as_mut().map(f);
            true
        }
        Err(_) => false,
    })
}

fn find_target(layout: &Layout, entry_id: &str) -> Option<Target> {
    layout
        .entries
        .get(entry_id)
        .and_then(|entry| layout.targets.get(&entry.target))
        .cloned()
}

/// 扫描应用库并顺手把每条目标的失效判定算好，两样一起带回主线程。
///
/// 在扫描线程上调用：表里的判定含快捷方式解析（每条一次 COM 解析加存在性检查），
/// 搬到这条线程之后，主线程重建视图与合并扫描结果只剩查表。
fn scan_with_invalid(
    platform: &dyn Platform,
) -> PlatformResult<(Vec<ScannedTarget>, HashMap<Target, bool>)> {
    let scan = platform.scan_library()?;
    let known = library::known_aumids(&scan);
    let table = scan
        .iter()
        .map(|scanned| {
            let invalid = library::is_target_invalid(&scanned.target, &known, platform);
            (scanned.target.clone(), invalid)
        })
        .collect();
    Ok((scan, table))
}

/// 扫描结果的来源分布，写日志用：形如「开始菜单 135、商店应用 14、桌面 0」。
/// 「添加窗口里怎么没有某个应用」先看这一行，分得清是没扫到还是被过滤规则藏了
fn summarize_sources(scan: &[ScannedTarget]) -> String {
    let (mut start_menu, mut store, mut desktop) = (0, 0, 0);
    for item in scan {
        match item.source {
            LibrarySource::UserStartMenu | LibrarySource::CommonStartMenu => start_menu += 1,
            LibrarySource::AppsFolder => store += 1,
            LibrarySource::Desktop => desktop += 1,
        }
    }
    format!("开始菜单 {start_menu}、商店应用 {store}、桌面 {desktop}")
}

/// 组装启动请求：显示设置里的提权/参数/工作目录优先，`admin` 参数可临时覆盖提权。
/// 参数与工作目录只对快捷方式与文件两类有意义（方案 4.7），其余类型不携带。
fn launch_request(target: &Target, admin: Option<bool>) -> LaunchRequest {
    let display = target.display();
    let editable = matches!(target, Target::Lnk { .. } | Target::File { .. });
    let (args, working_dir) = if editable {
        (
            display.and_then(|d| d.args.clone()),
            display
                .and_then(|d| d.working_dir.clone())
                .map(std::path::PathBuf::from),
        )
    } else {
        (None, None)
    };
    LaunchRequest {
        target: target.clone(),
        run_as_admin: admin.unwrap_or_else(|| display.map(|d| d.run_as_admin).unwrap_or(false)),
        args,
        working_dir,
    }
}

/// RGBA8 图标转 Slint 图像（不预乘 → from_rgba8 直色）。
fn to_image(icon: &RgbaIcon) -> Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(icon.width, icon.height);
    buffer.make_mut_bytes().copy_from_slice(&icon.pixels);
    Image::from_rgba8(buffer)
}

/// 主题常量表里的 `#RRGGBB`（不透明）或 `#RRGGBBAA` 串 → Slint 颜色。
/// 表是常量，格式错误属于程序员错误，直接 panic 暴露。
fn slint_color(hex: &str) -> slint::Color {
    let body = hex
        .strip_prefix('#')
        .expect("主题常量表里的色值必须以 # 开头");
    match body.len() {
        // 六位是 RRGGBB，补不透明的 alpha
        6 => slint::Color::from_argb_encoded(
            0xff00_0000 | u32::from_str_radix(body, 16).expect("主题常量表里的色值必须是十六进制"),
        ),
        // 八位是 RRGGBBAA，from_argb_encoded 要 ARGB：字节右旋 8 位把 alpha 挪到前面
        8 => slint::Color::from_argb_encoded(
            u32::from_str_radix(body, 16)
                .expect("主题常量表里的色值必须是十六进制")
                .rotate_right(8),
        ),
        _ => panic!("主题常量表里的色值长度必须是 6 或 8 位：{hex}"),
    }
}

/// 配色页的家族色卡：每张给五个色点加名字，照参考站那种"一排色点"的卡。
/// 原站精选的八套就显示原站的五个色值（顺序同原站，所见即原站的卡）；原创四套不是
/// 从原站来的，按当前亮暗变体从 token 里取五个代表色
fn build_swatches(dark: bool) -> Vec<FamilySwatch> {
    model::ColorFamily::ALL
        .iter()
        .map(|&family| {
            let tokens = model::theme_tokens(family, dark);
            // 原创四套的五个点从浅到深：窗口底、面板底、强调色、主文字、次要文字。
            // 不取主色（primary_bg）：亮变体里它与强调色同值，会画出两个一样的点
            let points = model::source_colors(family).unwrap_or([
                tokens.window_bg,
                tokens.panel_bg,
                tokens.accent,
                tokens.text,
                tokens.text_dim,
            ]);
            FamilySwatch {
                c0: slint_color(points[0]),
                c1: slint_color(points[1]),
                c2: slint_color(points[2]),
                c3: slint_color(points[3]),
                c4: slint_color(points[4]),
                label: family.display_name().into(),
            }
        })
        .collect()
}

thread_local! {
    static STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
    /// 全局热键句柄（含 manager）。app::run 里 install 后移交进来，常驻到退出。
    static HOTKEY: RefCell<Option<HotkeyHandle>> = const { RefCell::new(None) };
    /// 托盘图标。app::run 按设置创建或跳过图标后移交进来，设置里拨开关时在这里显隐。
    static TRAY: RefCell<Option<crate::tray::TrayIcon>> = const { RefCell::new(None) };
}

/// 只读地用一下热键句柄。
fn with_hotkey_handle<R>(f: impl FnOnce(&HotkeyHandle) -> R) -> Option<R> {
    HOTKEY.with(|cell| cell.borrow().as_ref().map(f))
}

/// 可变地用一下热键句柄（换绑）。
fn with_hotkey_handle_mut<R>(f: impl FnOnce(&mut HotkeyHandle) -> R) -> Option<R> {
    HOTKEY.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// 当前热键是否注册成功。
fn hotkey_registered() -> bool {
    with_hotkey_handle(|handle| handle.is_registered()).unwrap_or(false)
}

/// 当前设置里的热键组合（早于 attach 时为默认组合）。
pub fn current_hotkey_setting() -> model::Hotkey {
    STATE
        .with(|cell| cell.borrow().as_ref().map(|st| st.settings.hotkey.clone()))
        .unwrap_or_default()
}

/// 当前设置里的托盘图标开关（早于 attach 时按显示）。app::run 启动时读。
pub fn tray_icon_setting() -> bool {
    STATE
        .with(|cell| cell.borrow().as_ref().map(|st| st.settings.tray_icon))
        .unwrap_or(true)
}

/// 装好托盘图标，之后设置里的开关作用在它上面。app::run 创建之后调用。
pub fn install_tray(tray: crate::tray::TrayIcon) {
    TRAY.with(|cell| *cell.borrow_mut() = Some(tray));
}

/// 装好热键句柄并把初始注册状态写进热键行。app::run 里 install 之后调用。
pub fn install_hotkey(handle: HotkeyHandle) {
    let status = if handle.is_registered() {
        ""
    } else {
        "热键未注册，可能被其他程序占用"
    };
    HOTKEY.with(|cell| *cell.borrow_mut() = Some(handle));
    dispatch(|st| {
        st.with_app(|app| app.set_settings_hotkey_status(status.into()));
    });
}

/// 录制是否进行中。面板失焦隐藏拿它当豁免条件：按 Win 会把焦点抢给开始菜单。
pub fn hotkey_recording_active() -> bool {
    with_hotkey_handle(|handle| handle.is_recording()).unwrap_or(false)
}

/// 面板显示或隐藏时兜底复位录制态：这些时刻设置气泡一定已经关了。正常关闭
/// 走取消回调，这条防的是感知不到的关闭路径残留标志，把热键一直吞掉。
pub fn reset_hotkey_recording() {
    if !hotkey_recording_active() {
        return;
    }
    with_hotkey_handle(|handle| handle.set_recording(false));
    dispatch(|st| {
        st.with_app(|app| app.set_settings_hotkey_recording(false));
    });
}

/// 把面板接进 Slint 组件：读配置、初始化状态、设置全部回调、启动首次扫描。
///
/// 在 `app::run` 里 `App::new()` 之后调用一次。`store` 用于启动条目后的位置记忆。
pub fn attach(
    app: &App,
    platform: Arc<dyn Platform>,
    popups: Rc<PopupCounter>,
    store: JsonGeometryStore,
) -> Result<(), Box<dyn Error>> {
    let config_dir = platform.data_dirs()?.config;

    // 1. 读设置与布局（core/src/lib.rs 的文档顺序）。损坏时已备份并恢复默认。
    let (settings, layout) = load_or_recover(&config_dir);
    let mut settings = settings;
    let mut layout = layout;
    // 载入即收敛图标档位：历史文件里的坏值（四档之外）不收敛的话，排版与设置
    // 气泡档位芯片的选中态都会落在合法档之外（写路径之外的另一半兜底）
    settings.icon_size = model::nearest_icon_size(settings.icon_size as i32);
    settings.sync_panel(&mut layout.panel);
    // 开机自启以注册表实际值为准：安装器没勾选（不写 Run 值）或用户手动删了值，
    // 配置里残留的 true 不能当作真的开着；读不到时保持配置原值。
    sync_autostart_with_platform(&mut settings, platform.as_ref(), &config_dir);

    let hibernate_ok = platform.hibernate_available();

    let tabs_model = Rc::new(VecModel::from(Vec::new()));
    let rows_model = Rc::new(VecModel::from(Vec::new()));
    let hits_model = Rc::new(VecModel::from(Vec::new()));
    let color_swatches_model = Rc::new(VecModel::from(Vec::new()));
    let tab_menu_model = Rc::new(VecModel::from(Vec::new()));
    app.set_tabs(ModelRc::from(tabs_model.clone()));
    app.set_rows(ModelRc::from(rows_model.clone()));
    app.set_search_hits(ModelRc::from(hits_model.clone()));
    app.set_color_families(ModelRc::from(color_swatches_model.clone()));
    app.set_tab_menu_entries(ModelRc::from(tab_menu_model.clone()));

    // 添加窗口与属性窗口：常驻（hide 只是藏起来），句柄保存在 UiState 里
    let add_win = AddWindow::new()?;
    let props_win = PropsWindow::new()?;
    let _ = add_win.window().hide();
    let _ = props_win.window().hide();
    let add_rows_model = Rc::new(VecModel::from(Vec::new()));
    add_win.set_rows(ModelRc::from(add_rows_model.clone()));
    install_add_window_callbacks(&add_win);
    install_props_window_callbacks(&props_win);

    // platform 与 store 的本体都随状态进 UiState，关闭请求回调拿这对副本记几何
    let platform_for_close = Arc::clone(&platform);
    let store_for_close = store.clone();
    let mut st = UiState {
        app: app.as_weak(),
        platform,
        popups,
        store,
        config_dir,
        layout,
        settings,
        ids: IdGenerator::new(),
        current: TabRef::System,
        scan: Vec::new(),
        library: Vec::new(),
        scanned_names: HashMap::new(),
        invalid_by_target: HashMap::new(),
        known_aumids: std::collections::HashSet::new(),
        scan_invalid: HashMap::new(),
        search_cache: Vec::new(),
        tabs_model,
        rows_model,
        hits_model,
        color_swatches_model,
        tab_menu_model,
        hits_library_index: Vec::new(),
        icon_cache: IconCache::new(),
        icon_failed: std::collections::HashSet::new(),
        icon_inflight: 0,
        icon_queue: VecDeque::new(),
        identity_cells: HashMap::new(),
        content_width: 720.0,
        window_scale: 1.0,
        hibernate_ok,
        scanning: false,
        scan_again: false,
        menu_ctx: MenuCtx::Blank,
        confirm_ctx: None,
        rename_ctx: None,
        hotkey_waited_main: false,
        hotkey_record_timer: slint::Timer::default(),
        last_drop: 0,
        last_click: None,
        cols: 1,
        add: add_win,
        add_rows_model: add_rows_model.clone(),
        add_shown: Vec::new(),
        add_identity_cells: HashMap::new(),
        add_view: AddView::default(),
        props: props_win,
        props_ctx: None,
    };
    st.apply_look();
    st.sync_tab_menu_model(true);
    app.set_settings_theme(theme_index(st.settings.theme));
    app.set_settings_color_family(family_index(st.settings.color_family));
    app.set_settings_autostart(st.settings.autostart);
    app.set_settings_hide_icons(st.settings.hide_desktop_icons);
    app.set_settings_tray_icon(st.settings.tray_icon);
    // 热键行显示实际生效的组合：settings 里的键名解析不了时（install 已按默认
    // 组合兜底注册），按坏值显示会让用户以为坏组合生效
    let display = if crate::hotkey::to_global(&st.settings.hotkey).is_some() {
        st.settings.hotkey.to_display()
    } else {
        model::Hotkey::default().to_display()
    };
    app.set_settings_hotkey_display(display.into());
    st.refresh_tabs();
    st.refresh_rows();
    st.spawn_scan();
    install_callbacks(app);
    // Alt+F4 与系统关闭请求走和 Esc、失焦同一条收尾：panel::hide 把 PANEL_VISIBLE
    // 放回 false 并记住几何。不挂的话界面库默认只藏窗口，标志残留 true，热键切换与
    // 更新检查器的判断都被挡住，而 hide 在窗口不可见时早退，残留自己好不了。
    // 回调里只走 hide。hide 路径上唯一会借状态的是录制态的复位（reset_hotkey_recording），
    // 没在录制时不借，关闭请求在借用被占期间到来也安全
    {
        let app_weak = app.as_weak();
        let platform = platform_for_close;
        let store = store_for_close;
        app.window().on_close_requested(move || {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::hide(&app, platform.as_ref(), &store, "关闭请求");
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
    STATE.with(|cell| *cell.borrow_mut() = Some(st));
    eprintln!("[面板] 界面状态就绪");
    Ok(())
}

/// 读设置与布局，损坏时按默认值继续并打一行日志（方案 4.12）。
fn load_or_recover(config_dir: &std::path::Path) -> (Settings, Layout) {
    let settings = match storage::load_settings(config_dir) {
        Ok(outcome) => {
            let (value, backup) = outcome.as_parts();
            if let Some(backup) = backup {
                eprintln!(
                    "[配置] settings.json 损坏，已备份到 {} 并恢复默认",
                    backup.display()
                );
            }
            value.clone()
        }
        Err(error) => {
            eprintln!("[配置] 读取设置失败：{error}；按默认值继续");
            Settings::default()
        }
    };
    let layout = match storage::load_layout(config_dir) {
        Ok(outcome) => {
            let (value, backup) = outcome.as_parts();
            if let Some(backup) = backup {
                eprintln!(
                    "[配置] layout.json 损坏，已备份到 {} 并恢复默认",
                    backup.display()
                );
            }
            value.clone()
        }
        Err(error) => {
            eprintln!("[配置] 读取布局失败：{error}；按默认值继续");
            Layout::default()
        }
    };
    (settings, layout)
}

/// 启动时用真实开机自启状态校准设置：与配置不同就以实际 Run 值为准，同步内存设置
/// 并持久化到 settings.json。读取失败时不崩溃、保持配置原值；写盘失败只记日志，
/// 内存里的设置仍按实际状态生效（界面回写读的是同步后的 settings）。
fn sync_autostart_with_platform(
    settings: &mut Settings,
    platform: &dyn Platform,
    config_dir: &std::path::Path,
) {
    match platform.autostart_enabled() {
        Ok(actual) if actual != settings.autostart => {
            settings.autostart = actual;
            if let Err(error) = storage::save_settings(config_dir, settings) {
                eprintln!("[设置] 同步开机自启状态后保存失败：{error}");
            }
        }
        Ok(_) => {}
        Err(error) => {
            eprintln!("[设置] 读取开机自启状态失败：{error}；沿用设置中的值");
        }
    }
}

/// 设置全部界面回调。每个回调只做转发，逻辑在 `UiState` 的方法里（可测）。
fn install_callbacks(app: &App) {
    app.on_tab_selected(|index| {
        dispatch(|st| st.select_tab(index.max(0) as usize));
    });
    app.on_tab_context_requested(|index| {
        dispatch(|st| st.prepare_tab_menu(index.max(0) as usize));
    });
    app.on_tab_create_requested(|| {
        dispatch(|st| st.create_tab());
    });
    app.on_tab_rename_requested(|index| {
        dispatch(|st| st.tab_menu_action(index.max(0) as usize, action::TAB_RENAME));
    });
    app.on_tab_delete_requested(|index| {
        dispatch(|st| st.tab_menu_action(index.max(0) as usize, action::TAB_DELETE));
    });
    app.on_tab_move_requested(|from, to| {
        dispatch(|st| {
            let Some(tab_id) = st.tab_id_at(from.max(0) as usize) else {
                return; // 系统工具分页固定第一，不参与排序
            };
            // off-by-one：to 是界面标签下标（0=系统工具，普通页从 1 起），layout.tabs 不含系统工具，
            // 故落点插入下标 = to-1（indicator=0 时 saturating_sub 落到 0，即系统工具之后的第一位）。
            // move_tab 先 remove 再 insert，此处差 1 换算与界面列号一一对应，不可删改方向
            let to = (to.max(0) as usize).saturating_sub(1);
            if layout_ops::move_tab(&mut st.layout, &tab_id, to).is_ok() {
                st.persist();
                st.refresh_tabs();
            }
        });
    });
    app.on_entry_activated(|entry_id| {
        dispatch(|st| st.run_entry(&entry_id, None));
    });
    app.on_entry_menu_requested(|entry_id| {
        dispatch(|st| st.prepare_entry_menu(entry_id.to_string()));
    });
    app.on_menu_action(|act| {
        dispatch(|st| st.menu_action(act));
    });
    app.on_grid_width_changed(|width| {
        dispatch(|st| {
            st.content_width = width;
            // 列数只在宽度跨过"格宽加间距"的整倍数时才变；没变就不重建行模型
            //（拖边框的每一帧都走这里，重建是全量 set_vec）
            if grid::grid_columns(st.content_width, st.layout.panel.icon_size) != st.cols {
                st.refresh_rows();
            }
        });
    });
    // 设置覆盖层（右上角三横线）
    app.on_settings_theme_changed(|index| {
        dispatch(|st| st.set_theme_setting(index));
    });
    app.on_settings_family_changed(|index| {
        dispatch(|st| st.set_color_family_setting(index));
    });
    app.on_settings_autostart_changed(|on| {
        dispatch(|st| st.set_autostart_setting(on));
    });
    app.on_settings_hide_icons_changed(|on| {
        dispatch(|st| st.set_hide_icons_setting(on));
    });
    app.on_settings_tray_icon_changed(|on| {
        dispatch(|st| st.set_tray_icon_setting(on));
    });
    app.on_settings_icon_size_changed(|size| {
        dispatch(|st| st.set_icon_size_setting(size));
    });
    // 热键录制：开始与取消在气泡内，按键捕获域把 text 与修饰位交给这里判定
    app.on_settings_opened(|| {
        dispatch(|st| {
            st.sync_hotkey_recording_on_open();
        });
    });
    app.on_settings_hotkey_start(|| {
        dispatch(|st| st.start_hotkey_recording());
    });
    app.on_settings_hotkey_cancel(|| {
        dispatch(|st| st.stop_hotkey_recording());
    });
    app.on_settings_hotkey_captured(|text, ctrl, alt, shift, win| {
        dispatch(|st| st.hotkey_captured(&text, ctrl, alt, shift, win));
    });
    app.on_settings_hotkey_modifier_released(|text| {
        dispatch(|st| st.hotkey_released(&text));
    });
    // 搜索
    app.on_search_query_changed(|query| {
        dispatch(|st| st.handle_query(&query));
    });
    app.on_search_backspace(|| {
        dispatch(|st| {
            let query = st
                .with_app(|app| app.get_search_query())
                .unwrap_or_default();
            let trimmed: String = query
                .chars()
                .take(query.chars().count().saturating_sub(1))
                .collect();
            st.with_app(|app| app.set_search_query(trimmed.clone().into()));
            st.handle_query(&trimmed);
        });
    });
    app.on_search_move(|delta| {
        dispatch(|st| {
            let len = st.hits_model.row_count() as i32;
            if len == 0 {
                return;
            }
            let current = st.with_app(|app| app.get_search_selected()).unwrap_or(0);
            let next = (current + delta).clamp(0, len - 1);
            st.with_app(|app| app.set_search_selected(next));
        });
    });
    app.on_search_confirm(|| {
        dispatch(|st| {
            // 确认框/重命名框开着时 Enter 走各自的处理域（焦点在主面板时兜底）
            if st.confirm_ctx.is_some() {
                st.confirm_accepted();
                return;
            }
            if st.rename_ctx.is_some() {
                let value = st
                    .with_app(|app| app.get_rename_value())
                    .unwrap_or_default();
                st.apply_rename(value.to_string());
                return;
            }
            let selected = st
                .with_app(|app| app.get_search_selected())
                .unwrap_or(0)
                .max(0) as usize;
            let Some(&lib) = st.hits_library_index.get(selected) else {
                return;
            };
            st.run_library_item(lib);
            st.clear_search();
        });
    });
    // 拖动
    app.on_entry_drag_start(|entry_id, x, y| {
        dispatch(|st| st.entry_drag_move(&entry_id, x, y));
    });
    app.on_entry_drag_move(|entry_id, x, y| {
        dispatch(|st| st.entry_drag_move(&entry_id, x, y));
    });
    app.on_entry_dropped(|entry_id| {
        dispatch(|st| st.entry_drop(&entry_id));
    });
    // 弹出物
    app.on_rename_confirmed(|value| {
        dispatch(|st| st.apply_rename(value.to_string()));
    });
    app.on_rename_cancelled(|| {
        dispatch(|st| {
            st.rename_ctx = None;
            st.with_app(|app| app.invoke_close_rename());
        });
    });
    app.on_confirm_accepted(|| {
        dispatch(|st| st.confirm_accepted());
    });
    app.on_confirm_cancelled(|| {
        dispatch(|st| st.confirm_cancelled());
    });
}

/// 添加窗口的全部回调（逻辑在 `UiState` 方法里，可测）。
fn install_add_window_callbacks(add: &AddWindow) {
    add.on_query_changed(|text| {
        dispatch(|st| st.add_query_changed(text.to_string()));
    });
    add.on_type_filter_changed(|filter| {
        dispatch(|st| st.add_type_filter(filter));
    });
    add.on_only_new_toggled(|on| {
        dispatch(|st| st.add_only_new(on));
    });
    add.on_item_clicked(|index, ctrl, shift| {
        dispatch(|st| st.add_item_clicked(index.max(0) as usize, ctrl, shift));
    });
    add.on_add_selected_clicked(|| {
        dispatch(|st| st.add_selected_clicked());
    });
    add.on_pick_file_clicked(|| {
        dispatch(|st| st.add_pick(false));
    });
    add.on_pick_folder_clicked(|| {
        dispatch(|st| st.add_pick(true));
    });
    add.on_url_confirmed(|url| {
        dispatch(|st| st.add_url(url.to_string()));
    });
    add.on_close_requested(|| {
        dispatch(|st| st.close_add_window());
    });
    // 窗口关闭请求（Alt+F4）。与上面的组件回调 add.on_close_requested 是两回事：
    // 那个由界面里的关闭按钮与 Esc 触发，这个由窗口管理器的 WM_CLOSE 触发。
    // 借不到状态就拒绝这次关闭（窗口留着，稍后再关），硬藏会把名额的残留做回来
    add.window().on_close_requested(|| {
        if dispatch_if_free(|st| st.close_add_window()) {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
}

/// 属性窗口的全部回调。
fn install_props_window_callbacks(props: &PropsWindow) {
    props.on_confirmed(|name, path, args, working_dir, run_as_admin| {
        dispatch(|st| {
            st.apply_properties(
                name.to_string(),
                path.to_string(),
                args.to_string(),
                working_dir.to_string(),
                run_as_admin,
            );
        });
    });
    props.on_cancelled(|| {
        dispatch(|st| st.close_properties());
    });
    // 窗口关闭请求（Alt+F4）。借不到状态就拒绝这次关闭：窗口留着，等对话框关掉后
    // 再关一次，收尾照常走。硬藏会把 props_ctx 与名额的残留做回来
    props.window().on_close_requested(|| {
        if dispatch_if_free(|st| st.close_properties()) {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
}

/// `panel::show` 末尾的钩子：重置弹出物计数、清搜索、按当前几何刷新行。
/// 文件对话框的模态循环里点托盘会同步走到这里，而 dispatch 正持着状态借用：
/// 借不到就跳过这次刷新（窗口已经显示，下次唤出补上），不能重入 panic。
/// 这行日志同时是真机取证的依据。这里的借用与 `dispatch_if_free` 是同一种，
/// 有意内联不调它：托盘唤出这条修复不依赖关闭请求那条，两条可以各自回退
pub fn panel_shown() {
    STATE.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            eprintln!("[面板] 唤出刷新被跳过：状态正被对话框期间的操作占用");
            return;
        };
        if let Some(st) = slot.as_mut() {
            st.panel_shown();
        }
    });
}

/// Esc 分层处理。返回 true 表示 Esc 已被弹出物/搜索消费（不隐藏面板）。
pub fn handle_esc() -> bool {
    dispatch(|st| st.handle_esc()).unwrap_or(false)
}

/// 资源管理器拖入（winit DroppedFile 转发）。
pub fn dropped_file(path: PathBuf) {
    dispatch(|st| st.accept_drop(path));
}
