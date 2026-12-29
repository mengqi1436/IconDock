//! 面板界面的应用状态与 Slint 接线。
//!
//! 线程分工：主线程独占 Slint 组件；扫描和取图标放后台线程，结果经
//! `slint::invoke_from_event_loop` 回主线程改模型。`slint::Weak` 和 `Rc` 不能跨线程，
//! 所以后台线程闭包只带 `Arc<dyn Platform>` 和普通数据。
//!
//! 网格模型是"行的模型里再套每行的条目模型"；条目结构体定义在 `ui/common.slint`。
//! 布局每次改动后先 `Settings::sync_panel` 再 `save_layout`。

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

/// 热键录制超时兜底：点设置外面关掉气泡时界面收不到关闭通知，超时退出录制，免得一直吞热键。
const HOTKEY_RECORDING_TIMEOUT: Duration = Duration::from_secs(15);

/// 用户习惯双击：400 毫秒内同一条目的第二次点击在这里吞掉，避免启动或添加两次。
const DOUBLE_CLICK_DEBOUNCE: Duration = Duration::from_millis(400);

/// 当前选中的标签：系统工具标签不在 `layout.tabs` 里，用 `System` 表示。
#[derive(Debug, Clone, PartialEq, Eq)]
enum TabRef {
    System,
    Tab(String),
}

#[derive(Debug, Clone)]
enum MenuCtx {
    /// 条目（含系统工具条目，以 `system:` 前缀区分）
    Entry(String),
    /// 标签在界面模型里的下标（0 是系统工具）
    Tab(usize),
    /// 标签内容区的空白处
    Blank,
}

#[derive(Debug, Clone)]
enum RenameCtx {
    Tab(String),
    Entry(String),
}

#[derive(Debug, Default)]
struct AddView {
    query: String,
    type_filter: TypeFilter,
    only_new: bool,
    /// 多选条目的 `library` 下标
    selected: std::collections::BTreeSet<usize>,
    /// Shift 范围选择的起点（筛选后列表的下标）
    anchor: usize,
}

/// 面板的全部状态，只在主线程访问。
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

    scan: Vec<ScannedTarget>,
    library: Vec<LibraryItem>,
    /// 目标标识到扫描名的映射，显示名找不到时兜底
    scanned_names: HashMap<String, String>,
    invalid_by_target: HashMap<String, bool>,
    known_aumids: std::collections::HashSet<String>,
    /// 扫描线程顺带算好的失效判定表；查不到的目标才在主线程现算
    scan_invalid: HashMap<Target, bool>,
    /// 与 `library` 按下标一一对应的名称索引缓存
    search_cache: search_ui::IndexCache,

    tabs_model: Rc<VecModel<UiTab>>,
    rows_model: Rc<VecModel<UiRow>>,
    hits_model: Rc<VecModel<SearchHit>>,
    /// 配色页的十二张家族色卡：参考站八套用原站五色，原创四套随亮暗变化
    color_swatches_model: Rc<VecModel<FamilySwatch>>,
    tab_menu_model: Rc<VecModel<MenuEntry>>,
    /// 搜索结果对应的 `library` 下标
    hits_library_index: Vec<usize>,

    icon_cache: IconCache,
    /// 提取失败过的键：本次运行不再重试，免得每次刷新都发注定失败的请求
    icon_failed: std::collections::HashSet<IconKey>,
    icon_inflight: usize,
    /// 提取名额满了后排队的请求；连同目标一起存，因为搜索和添加窗口的条目未必在当前标签布局里
    icon_queue: VecDeque<(IconKey, Target)>,
    /// 目标标识在网格模型里的 (行, 列) 位置，图标晚到时按位置补图
    identity_cells: HashMap<String, Vec<(usize, usize)>>,

    /// 内容区逻辑宽度
    content_width: f32,
    /// 窗口缩放倍率，像素尺寸 = 图标档位乘它
    window_scale: f32,
    hibernate_ok: bool,
    scanning: bool,
    /// 扫描中又收到扫描请求时置上，等这轮结束再补扫一轮
    scan_again: bool,

    menu_ctx: MenuCtx,
    confirm_ctx: Option<SystemTool>,
    rename_ctx: Option<RenameCtx>,
    /// 本次热键录制是否已按过非修饰键，用来判断单按 Win 直接松开
    hotkey_waited_main: bool,
    hotkey_record_timer: slint::Timer,
    /// 拖动最近一次算出的落点
    last_drop: usize,
    /// 上次点击的键和时刻，给启动与添加去抖
    last_click: Option<(String, Instant)>,
    /// 当前内容区算出的列数
    cols: usize,

    // 添加与属性窗口常驻内存，hide 只是藏起来，句柄存在这里防销毁
    add: AddWindow,
    add_rows_model: Rc<VecModel<AddRow>>,
    /// 筛选后显示的条目（元素是 `library` 下标），点击时按它换算
    add_shown: Vec<usize>,
    add_identity_cells: HashMap<String, Vec<(usize, usize)>>,
    add_view: AddView,
    props: PropsWindow,
    /// 属性窗口正在编辑的条目 ID
    props_ctx: Option<String>,
}

impl UiState {
    fn with_app<R>(&self, f: impl FnOnce(&App) -> R) -> Option<R> {
        self.app.upgrade().map(|app| f(&app))
    }

    /// 图标像素边长（档位乘窗口缩放）。
    fn phys_icon_size(&self) -> u32 {
        let logical = self.layout.panel.icon_size.max(16);
        ((logical as f32) * self.window_scale).round().max(16.0) as u32
    }

    /// 当前普通标签 ID；在系统工具标签时返回 None。
    fn current_tab_id(&self) -> Option<&str> {
        match &self.current {
            TabRef::System => None,
            TabRef::Tab(id) => Some(id),
        }
    }

    /// 按设置写入主题颜色和网格尺寸，并重建配色色卡。三个窗口各有自己的 Theme，要分别写。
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
        self.color_swatches_model.set_vec(build_swatches(dark));
        let icon = self.layout.panel.icon_size;
        let left = matches!(
            self.layout.panel.tab_bar,
            icondock_core::model::TabBarPos::Left
        );
        // 添加窗口和属性窗口是独立顶层窗口，Theme 各有一份，漏写它们颜色就不跟着变
        set_colors(&self.add.global::<Theme>());
        set_colors(&self.props.global::<Theme>());
        self.with_app(|app| {
            set_colors(&app.global::<Theme>());
            app.set_icon_size(icon as i32);
            // 界面尺寸只从 grid 模块取，界面画的和落点算的是同一套数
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

    /// 重建标签栏模型：第一项固定为系统工具，后面是普通标签。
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
        // 当前选中的标签若已被删掉，退回系统工具标签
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
                        // 不在应用库视图里的目标，先查扫描表，查不到再当场算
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

    /// 先查缓存，没有就后台提取；提取名额满了先排队，返回 (图标, 是否有图标)。
    fn icon_or_request(&mut self, key: &IconKey, target: Option<Target>) -> (Image, bool) {
        // 锁定、睡眠、关机这类动作工具没有外壳图标可提取，直接交给界面画矢量图标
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
        // 名额满了必须记下排队，等 refill_icons 补发；直接丢掉的话这批图标就再也不来了
        self.icon_queue.push_back((key.clone(), target));
        (Image::default(), false)
    }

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

    /// 图标提取回来后更新缓存和已显示的格子，再补发排队的请求。
    fn icon_arrived(&mut self, key: IconKey, result: PlatformResult<Option<RgbaIcon>>) {
        self.icon_inflight = self.icon_inflight.saturating_sub(1);
        match result {
            Ok(Some(rgba)) => {
                let img = to_image(&rgba);
                self.icon_cache.insert(key.clone(), img.clone());
                self.spread_icon(&key.identity, img);
            }
            Ok(None) => {
                // 记进失败表，本次运行不再反复提取它，界面先用占位图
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

    /// 有空出的提取名额时补发排队请求；用户换过图标档位后，旧尺寸的请求直接跳过。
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

    /// 图标提取好后，补进网格、搜索结果和添加窗口里所有用到它的格子。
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

    /// 重建当前标签的行模型。
    fn refresh_rows(&mut self) {
        self.cols = grid::grid_columns(self.content_width, self.layout.panel.icon_size);
        let entries = self.collect_entries();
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

    /// 先查扫描带回的失效判定表，查不到再当场算（免得重复解析快捷方式）。
    fn target_invalid(&self, target: &Target) -> bool {
        match self.scan_invalid.get(target) {
            Some(flag) => *flag,
            None => library::is_target_invalid(target, &self.known_aumids, self.platform.as_ref()),
        }
    }

    /// 把扫描结果合并进应用库，并刷新网格和添加窗口。
    fn apply_scan(&mut self, scan: Vec<ScannedTarget>) {
        // 扫描到的桌面快捷方式带解析结果，顺手补全布局里同路径的旧快捷方式
        if library::merge_resolved_from_scan(&mut self.layout, &scan) {
            self.persist();
        }
        self.scan = scan;
        self.rebuild_library();
        self.refresh_rows();
        self.refresh_add_rows();
    }

    /// 重建应用库视图和查找用的映射表。
    fn rebuild_library(&mut self) {
        self.scanned_names.clear();
        for scanned in &self.scan {
            self.scanned_names
                .insert(scanned.target.identity_key(), scanned.name.clone());
        }
        self.known_aumids = library::known_aumids(&self.scan);
        // 包成 Some 是让视图直接采信 target_invalid 的结果，不在建视图时重做快捷方式解析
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

    /// 按输入更新搜索覆盖层，最多显示 50 条。
    fn handle_query(&mut self, query: &str) {
        let hits = search_ui::search_with_limit(
            &self.library,
            &mut self.search_cache,
            query,
            self.platform.as_ref(),
        );
        self.hits_library_index = hits;
        // 先把字段拷出来，免得还借用着 self.library 时又去可变借用 self 请求图标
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
                // 填在搜索结果列表里的位置，供界面高亮、上下键和回车定位；不能用 library 下标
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

    /// 启动搜索结果条目，启动成功后隐藏面板。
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

    /// 同一键在 400 毫秒内的重复点击返回 true（双击只算一次）；每次点击都刷新计时。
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

    /// 执行系统工具；需要确认的在这里先弹确认框，确认后才去后台执行。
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

    /// 保存布局，失败只记日志，不中断界面。
    fn persist(&mut self) {
        if let Err(error) =
            actions::persist_layout(&mut self.layout, &self.settings, &self.config_dir)
        {
            eprintln!("[保存] 布局写入失败：{error}");
        }
    }

    /// 后台扫描应用库，顺便算好失效判定；扫描中又收到请求就结束后补扫一轮。
    fn spawn_scan(&mut self) {
        if self.scanning {
            self.scan_again = true;
            return;
        }
        self.scanning = true;
        self.scan_again = false;
        // 在主线程只收集缺解析结果的快捷方式路径，解析放到后台线程做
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

    /// 新快捷方式还没解析结果时，触发后台补解析。
    fn complete_lnk_async(&mut self) {
        if !library::missing_lnk_paths(&self.layout).is_empty() {
            self.spawn_scan();
        }
    }

    fn refresh_library_async(&mut self) {
        self.refresh_rows();
        self.spawn_scan();
    }

    /// 记录右键的是哪个条目，并把菜单可用项写到界面属性（界面随即弹出菜单）。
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

    fn prepare_tab_menu(&mut self, index: usize) {
        let is_system = index == 0;
        self.menu_ctx = MenuCtx::Tab(index);
        self.sync_tab_menu_model(is_system);
    }

    /// 分派菜单动作。空白处菜单和系统工具勾选先看独立编号，不看 `menu_ctx`。
    fn menu_action(&mut self, act: i32) {
        match menus::blank_menu_action(act) {
            Some(BlankMenuAction::OpenAddWindow) => return self.open_add_window(),
            Some(BlankMenuAction::SortByName) => return self.sort_current_tab(),
            Some(BlankMenuAction::NewTab) => return self.create_tab(),
            Some(BlankMenuAction::Quit) => {
                // 走正常退出流程，运行标记和单实例锁才会被清理
                let _ = slint::quit_event_loop();
                return;
            }
            None => {}
        }
        // 勾选编号独立，点哪项就切哪项，不受上次右键上下文影响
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
                // 借 explorer 的 /select 参数打开文件夹并选中目标
                let Some(explorer) = actions::explorer_path() else {
                    eprintln!("[打开位置] 取不到 Windows 目录（SystemRoot），无法打开所在位置");
                    return;
                };
                let opener = Target::File {
                    path: explorer.to_string_lossy().into_owned(),
                    display: Display::default(),
                };
                let platform = Arc::clone(&self.platform);
                // 解析快捷方式要调 COM 和查磁盘，放后台线程做，避免卡住界面
                std::thread::spawn(move || {
                    // 优先定位到快捷方式指向的程序本体；解析失败或目标不存在就退回定位快捷方式自己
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
                    // 用户可能选了 exe 或文件夹，按实际类型归类，不能一律当快捷方式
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

    fn editable_target(&self, entry_id: &str) -> Option<Target> {
        let target = find_target(&self.layout, entry_id)?;
        target.display().is_some().then(|| target.clone())
    }

    /// 弹文件选择框期间计入弹窗数，防止面板因为失去焦点自己藏起来。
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
        // 这两项不需要标签 ID，系统工具标签（下标 0，没有 tab_id）的菜单里也有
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
            return None;
        }
        self.layout.tabs.get(index - 1).map(|t| t.id.clone())
    }

    fn sort_current_tab(&mut self) {
        let Some(tab_id) = self.current_tab_id().map(str::to_owned) else {
            return;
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

    fn entry_drop(&mut self, entry_id: &str) {
        let Some(tab_id) = self.current_tab_id().map(str::to_owned) else {
            // 系统工具列表按 enabled_tools 的顺序排；move_tool 和普通移动一样按先删后插理解落点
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

    /// 接收从资源管理器拖进来的文件或快捷方式。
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

    /// 面板显示后的收尾：刷新外观和几何，并重算仍开着的弹窗计数。
    fn panel_shown(&mut self) {
        // 跟随系统时每次唤出重读系统深浅色，系统切换后不用重启就生效
        self.apply_look();
        // 计数清零后把还开着的添加、属性窗口补回去；漏补的话它们关闭时多减一次，面板会误隐藏
        self.popups.reset();
        for _ in 0..(self.add_open() as u32 + u32::from(self.props_ctx.is_some())) {
            self.popups.push();
        }
        self.confirm_ctx = None;
        self.rename_ctx = None;
        // 重新读窗口缩放和宽度，外部显示器或窗口大小可能变过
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

    /// Esc 依次关确认框、重命名框、清空搜索词、收起搜索栏；都没处理返回 false，交给调用方隐藏面板。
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
        // 搜索词已空但搜索栏还开着：这次 Esc 先收搜索栏，不往下隐藏面板
        if self.with_app(|app| app.get_search_open()).unwrap_or(false) {
            self.with_app(|app| app.set_search_open(false));
            return true;
        }
        false
    }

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
        // 选中态按生效后的设置重新算并写回（与 attach 初始同步同一套算法）；不回写芯片会一直停在旧选择上
        let index = theme_index(self.settings.theme);
        self.with_app(|app| app.set_settings_theme(index));
    }

    /// 切换配色家族并立即生效；亮暗仍由主题设置决定。
    fn set_color_family_setting(&mut self, index: i32) {
        let all = model::ColorFamily::ALL;
        let index = (index.max(0) as usize).min(all.len() - 1);
        self.settings.color_family = all[index];
        self.apply_look();
        self.persist_settings();
        // 界面传来的下标可能被夹紧过，按实际生效家族的位置回写，免得选中框和显示的颜色对不上
        let index = family_index(self.settings.color_family);
        self.with_app(|app| app.set_settings_color_family(index));
    }

    fn set_autostart_setting(&mut self, on: bool) {
        if let Err(error) = self.platform.set_autostart_enabled(on) {
            // 写注册表失败就不改设置，下面会把开关拨回实际值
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

    /// 显示或隐藏托盘图标；切换失败时不改设置，把开关拨回原值。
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
                // 测试环境没装托盘组件，只改设置即可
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

    /// 改图标档位：先同步进 layout.panel 再应用外观，列数和图标缓存尺寸随之重算。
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

    /// 系统工具标签菜单带全部工具勾选项；普通标签菜单是重命名、删除、添加和新建分页。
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

    /// 勾选或取消一个系统工具：保存设置，并刷新系统工具网格和标签右键菜单的勾选状态。
    fn set_tool_enabled_setting(&mut self, tool: SystemTool, on: bool) {
        if self.settings.is_tool_enabled(tool) == on {
            return;
        }
        self.settings.set_tool_enabled(tool, on);
        self.persist_settings();
        self.refresh_rows();
        self.sync_tab_menu_model(matches!(self.menu_ctx, MenuCtx::Tab(0)));
    }

    /// 开始录制热键：暂停响应原热键，把按键交给录制捕获框。
    fn start_hotkey_recording(&mut self) {
        self.hotkey_waited_main = false;
        with_hotkey_handle(|handle| handle.set_recording(true));
        self.with_app(|app| {
            app.set_settings_hotkey_recording(true);
            app.set_settings_hotkey_status("".into());
        });
        // 点外面关掉设置气泡时收不到关闭通知，靠超时退出录制，避免一直吞掉热键
        self.hotkey_record_timer.start(
            slint::TimerMode::SingleShot,
            HOTKEY_RECORDING_TIMEOUT,
            || {
                dispatch(|st| st.stop_hotkey_recording());
            },
        );
    }

    /// 退出录制态，不改原热键，只按当前注册情况刷新提示。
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

    /// 处理录制中按下的键。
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

    /// 单按 Win 没搭配其他键就直接松开时，提示不可用并继续留在录制状态。
    fn hotkey_released(&mut self, text: &str) {
        if !hotkey::is_meta_release(text) || self.hotkey_waited_main {
            return;
        }
        let recording = hotkey_recording_active();
        if recording {
            self.with_app(|app| app.set_settings_hotkey_status("此键无法使用".into()));
        }
    }

    /// 重新打开设置时清掉残留录制状态：点外面关掉设置时收不到通知，不清会一直吞热键。
    /// 不动状态行文字，上面可能还留着上次换绑失败的提示。
    fn sync_hotkey_recording_on_open(&mut self) {
        if !hotkey_recording_active() {
            return;
        }
        self.hotkey_waited_main = false;
        self.hotkey_record_timer.stop();
        with_hotkey_handle(|handle| handle.set_recording(false));
        self.with_app(|app| app.set_settings_hotkey_recording(false));
    }

    /// 试注册新热键：成功保存并更新显示，失败恢复原热键并提示。
    fn apply_hotkey_setting(&mut self, cfg: model::Hotkey) {
        // 先退出录制态；不退出的话标志要等到超时，刚录好的热键也会一直被吞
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
                // 恢复原热键已在 rebind 里做完；这句提示保留到下次录制或换绑成功
                self.with_app(|app| {
                    app.set_settings_hotkey_status("注册失败，已保留原热键".into());
                });
            }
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

    /// 打开添加窗口：先显示现有列表再后台刷新，弹窗计数防面板失焦隐藏。
    fn open_add_window(&mut self) {
        if self.add_open() {
            return;
        }
        self.popups.push();
        self.add_view.selected.clear();
        self.add_view.anchor = 0;
        self.add_rows_model.set_vec(Vec::new());
        let _ = self.add.show();
        // 设为工具窗口，不占任务栏按钮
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

    /// 添加窗口筛选：类型和"只看未添加"交给 `filter_items`，名称匹配复用搜索索引。
    fn add_filtered_indices(&self) -> Vec<usize> {
        let query = LibraryQuery {
            type_filter: self.add_view.type_filter,
            only_not_in_tabs: self.add_view.only_new,
            ..Default::default()
        };
        // filter_items 保持原顺序，用两个指针同步往前走，把筛出的项换回它在 library 里的下标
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
        // 先拷出字段再请求图标，避免借用 library 和可变借用 self 冲突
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
                // 必须填筛选结果里的位置（点击时拿它查 add_shown）；不筛选时它碰巧等于 library 下标，填错也难发现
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

    /// 添加窗口点条目：直接加入当前标签（窗口不关）；Ctrl 多选，Shift 连选。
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
        // 吞掉双击的第二次，免得习惯性双击加进两个一样的条目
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

    /// 加到当前普通标签（当前是系统工具标签时加到第一个普通标签，没有就新建），保存并刷新。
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

    fn open_properties(&mut self, entry_id: &str) {
        if self.props_ctx.is_some() {
            return;
        }
        let Some(target) = find_target(&self.layout, entry_id) else {
            return;
        };
        let Some(display) = target.display().cloned() else {
            return;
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
        // 设为工具窗口，不占任务栏按钮
        let _ = icondock_platform::set_tool_window(crate::panel::hwnd_of(self.props.window()));
    }

    fn close_properties(&mut self) {
        if self.props_ctx.take().is_some() {
            let _ = self.props.hide();
            self.popups.pop();
        }
    }

    /// 属性窗口点确定：写回名称、路径、参数、工作目录和提权设置。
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

/// 空字符串存成 None，表示"用默认值"。
fn non_empty(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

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

/// 主题对应三段按钮的下标（0 跟随系统、1 浅色、2 深色）；初始同步和改动回写共用同一换算。
fn theme_index(theme: model::Theme) -> i32 {
    match theme {
        icondock_core::model::Theme::Light => 1,
        icondock_core::model::Theme::Dark => 2,
        icondock_core::model::Theme::System => 0,
    }
}

/// 配色家族在 [`model::ColorFamily::ALL`] 里的下标。
fn family_index(family: model::ColorFamily) -> i32 {
    model::ColorFamily::ALL
        .iter()
        .position(|candidate| *candidate == family)
        .unwrap_or(0) as i32
}

/// 在主线程状态上执行操作。里面用 `borrow_mut` 独占状态，上一次还没执行完又调进来会 panic，
/// 所以会被自家窗口消息同步触发的入口要改用 `try_borrow_mut`。
fn dispatch<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut slot = cell.borrow_mut();
        slot.as_mut().map(f)
    })
}

/// 不抢占状态借用：正被占用就直接返回 false。给添加、属性窗口的 Alt+F4 关窗回调兜底用；
/// 借不到宁可这次不关，也不能硬藏窗口把弹窗计数和编辑状态留乱。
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

/// 在后台扫描线程里扫描应用库并算好失效判定。判定要解析快捷方式（COM 和查磁盘），
/// 放这里算完，主线程重建列表时只查表。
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

/// 日志里的扫描来源统计：分不清"应用没扫到"还是"被过滤规则藏起来"时先看它。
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

/// 组装启动请求；`admin` 可临时覆盖设置里的提权开关，参数和工作目录只对快捷方式、文件生效。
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

/// 未预乘透明度的 RGBA 字节交给 `from_rgba8` 转成 Slint 图像。
fn to_image(icon: &RgbaIcon) -> Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(icon.width, icon.height);
    buffer.make_mut_bytes().copy_from_slice(&icon.pixels);
    Image::from_rgba8(buffer)
}

/// 把主题表里的 `#RRGGBB` 或 `#RRGGBBAA` 转成 Slint 颜色；常量表写错格式属于程序 bug，直接 panic。
fn slint_color(hex: &str) -> slint::Color {
    let body = hex
        .strip_prefix('#')
        .expect("主题常量表里的色值必须以 # 开头");
    match body.len() {
        6 => slint::Color::from_argb_encoded(
            0xff00_0000 | u32::from_str_radix(body, 16).expect("主题常量表里的色值必须是十六进制"),
        ),
        // 常量表是 RRGGBBAA，from_argb_encoded 要 ARGB，把最后的 alpha 循环移到最前
        8 => slint::Color::from_argb_encoded(
            u32::from_str_radix(body, 16)
                .expect("主题常量表里的色值必须是十六进制")
                .rotate_right(8),
        ),
        _ => panic!("主题常量表里的色值长度必须是 6 或 8 位：{hex}"),
    }
}

/// 配色页的家族色卡：参考站八套直接显示原站五色（顺序也不动），原创四套按当前亮暗取五个代表色。
fn build_swatches(dark: bool) -> Vec<FamilySwatch> {
    model::ColorFamily::ALL
        .iter()
        .map(|&family| {
            let tokens = model::theme_tokens(family, dark);
            // 不取 primary_bg：亮色模式下它和 accent 同值，色卡上会出现两个一样的点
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
    /// 全局热键句柄，启动安装后常驻到退出。
    static HOTKEY: RefCell<Option<HotkeyHandle>> = const { RefCell::new(None) };
    /// 托盘图标组件，设置里的开关通过它显示或隐藏图标。
    static TRAY: RefCell<Option<crate::tray::TrayIcon>> = const { RefCell::new(None) };
}

fn with_hotkey_handle<R>(f: impl FnOnce(&HotkeyHandle) -> R) -> Option<R> {
    HOTKEY.with(|cell| cell.borrow().as_ref().map(f))
}

fn with_hotkey_handle_mut<R>(f: impl FnOnce(&mut HotkeyHandle) -> R) -> Option<R> {
    HOTKEY.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn hotkey_registered() -> bool {
    with_hotkey_handle(|handle| handle.is_registered()).unwrap_or(false)
}

/// 当前生效的热键；界面状态还没初始化时返回默认热键。
pub fn current_hotkey_setting() -> model::Hotkey {
    STATE
        .with(|cell| cell.borrow().as_ref().map(|st| st.settings.hotkey.clone()))
        .unwrap_or_default()
}

/// 托盘图标开关；界面状态还没初始化时默认显示。
pub fn tray_icon_setting() -> bool {
    STATE
        .with(|cell| cell.borrow().as_ref().map(|st| st.settings.tray_icon))
        .unwrap_or(true)
}

pub fn install_tray(tray: crate::tray::TrayIcon) {
    TRAY.with(|cell| *cell.borrow_mut() = Some(tray));
}

/// 保存热键句柄，并把初始注册状态写到设置的热键状态行。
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

/// 是否正在录热键。面板失焦隐藏会跳过这种状态：按 Win 键会把焦点交给开始菜单，面板不该因此消失。
pub fn hotkey_recording_active() -> bool {
    with_hotkey_handle(|handle| handle.is_recording()).unwrap_or(false)
}

/// 面板显示或隐藏时复位录制状态：这时设置气泡肯定已经关了，清掉残留标志免得热键一直被吞。
pub fn reset_hotkey_recording() {
    if !hotkey_recording_active() {
        return;
    }
    with_hotkey_handle(|handle| handle.set_recording(false));
    dispatch(|st| {
        st.with_app(|app| app.set_settings_hotkey_recording(false));
    });
}

/// 初始化面板状态、接好全部回调并启动第一次扫描；在 `App::new()` 之后调用一次。
pub fn attach(
    app: &App,
    platform: Arc<dyn Platform>,
    popups: Rc<PopupCounter>,
    store: JsonGeometryStore,
) -> Result<(), Box<dyn Error>> {
    let config_dir = platform.data_dirs()?.config;

    // 读设置和布局，文件损坏时读函数已备份并给回默认值
    let (settings, layout) = load_or_recover(&config_dir);
    let mut settings = settings;
    let mut layout = layout;
    // 旧配置里可能存了非法档位，不夹回合法档位会让网格和设置按钮的选中态都出格
    settings.icon_size = model::nearest_icon_size(settings.icon_size as i32);
    settings.sync_panel(&mut layout.panel);
    // 自启以系统注册表为准：用户手动删掉自启项后，配置文件里残留的开着不能当真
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

    // 添加和属性窗口常驻不销毁，关闭只是 hide
    let add_win = AddWindow::new()?;
    let props_win = PropsWindow::new()?;
    let _ = add_win.window().hide();
    let _ = props_win.window().hide();
    let add_rows_model = Rc::new(VecModel::from(Vec::new()));
    add_win.set_rows(ModelRc::from(add_rows_model.clone()));
    install_add_window_callbacks(&add_win);
    install_props_window_callbacks(&props_win);

    // 本体移交 UiState；另留一份给关闭窗口回调用来记位置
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
    // 设置里的热键组合解析失败时，程序实际注册的是默认组合；界面要显示实际生效的那个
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
    // 系统关窗（Alt+F4）也必须走 panel::hide：它会清"面板可见"标记并记住位置。
    // 只让界面库默认藏窗口的话，标记残留为 true，之后热键切换会失灵，而且 hide 看见窗口已藏就直接返回，修不回来。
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

/// 读设置与布局；损坏时按默认值继续并记日志（存储层会把坏文件备份）。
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

/// 启动时用系统实际的开机自启状态校准设置并写盘；读系统失败时保留配置原值。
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
                return;
            };
            // 界面下标 0 是系统工具（固定第一，不参与排序），普通标签从 1 起；layout.tabs 不含系统工具，所以落点减 1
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
            // 拖窗口边框每一帧都会报宽度，只有列数真变了才重建网格，免得拖动时全量刷新
            if grid::grid_columns(st.content_width, st.layout.panel.icon_size) != st.cols {
                st.refresh_rows();
            }
        });
    });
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
            // 确认框或重命名框开着时，回车交给它们处理，不触发搜索启动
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
    app.on_entry_drag_start(|entry_id, x, y| {
        dispatch(|st| st.entry_drag_move(&entry_id, x, y));
    });
    app.on_entry_drag_move(|entry_id, x, y| {
        dispatch(|st| st.entry_drag_move(&entry_id, x, y));
    });
    app.on_entry_dropped(|entry_id| {
        dispatch(|st| st.entry_drop(&entry_id));
    });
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
    // 注意同名不同物：上面的 add.on_close_requested 是界面关闭按钮和 Esc 调的组件回调；
    // 这个 window().on_close_requested 是系统关窗（Alt+F4）。借不到状态时宁可这次不关，
    // 硬藏窗口会把弹窗计数和输入状态留乱。
    add.window().on_close_requested(|| {
        if dispatch_if_free(|st| st.close_add_window()) {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
}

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
    // 借不到状态就这次不关，避免跳过 close_properties 的收尾，把 props_ctx 和弹窗计数留乱
    props.window().on_close_requested(|| {
        if dispatch_if_free(|st| st.close_properties()) {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
}

/// 面板显示后的钩子。文件对话框的模态循环里点托盘会同步走到这里，而 `dispatch` 正占着状态借用，
/// 再借一次会 panic，所以这里用 `try_borrow_mut`：借不到就跳过本次刷新（下次唤出会补上）。
/// 有意不共用 `dispatch_if_free`，让托盘唤出和关窗两处互不牵连。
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

/// 处理 Esc；返回 true 表示已消费，不隐藏面板。
pub fn handle_esc() -> bool {
    dispatch(|st| st.handle_esc()).unwrap_or(false)
}

pub fn dropped_file(path: PathBuf) {
    dispatch(|st| st.accept_drop(path));
}
