//! 数据模型：布局（`docs/DESIGN.md` 6.2）、设置（4.11）与目标相关的通用方法。
//!
//! 序列化形状以设计文档 6.2 节的 JSON 示例为准。已发布的字段形状不能改动，
//! 否则老版本程序读不了新配置。

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// 条目指向的目标。四类可以启动的目标加系统工具，见方案 4.3 与 4.6。
///
/// 同一个目标可以被多个条目引用，所以重命名、自定义图标、是否提权这些显示设置
/// 存在目标上，在所有分页一致。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Target {
    #[serde(rename = "lnk")]
    Lnk {
        path: String,
        display: Display,
        /// 快捷方式解析出的真实目标绝对路径快照（含参数与工作目录）。
        /// `.lnk` 还在时启动仍按 `.lnk` 走；`.lnk` 被删后才用它回退。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved: Option<ResolvedShortcut>,
    },
    #[serde(rename = "appx")]
    Appx { aumid: String, display: Display },
    #[serde(rename = "file")]
    File { path: String, display: Display },
    #[serde(rename = "folder")]
    Folder { path: String, display: Display },
    #[serde(rename = "url")]
    Url { url: String, display: Display },
    #[serde(rename = "system")]
    System { tool: SystemTool },
}

/// 快捷方式解析出的真实目标快照。`args` / `working_dir` 是快捷方式自带的启动参数与
/// 起始位置，回退启动时作为 `Display` 覆盖的兜底。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResolvedShortcut {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
}

/// 目标的相等与哈希只看身份与显示设置，不看 `resolved` 快照：旧布局里没有快照的
/// 快捷方式与刚扫描出来带快照的同一条目必须视为同一目标，否则会在应用库里重复、
/// 失效表与图标缓存全部落空。
impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Target::Lnk {
                    path: a,
                    display: ad,
                    ..
                },
                Target::Lnk {
                    path: b,
                    display: bd,
                    ..
                },
            ) => a == b && ad == bd,
            (
                Target::Appx {
                    aumid: a,
                    display: ad,
                },
                Target::Appx {
                    aumid: b,
                    display: bd,
                },
            ) => a == b && ad == bd,
            (
                Target::File {
                    path: a,
                    display: ad,
                },
                Target::File {
                    path: b,
                    display: bd,
                },
            ) => a == b && ad == bd,
            (
                Target::Folder {
                    path: a,
                    display: ad,
                },
                Target::Folder {
                    path: b,
                    display: bd,
                },
            ) => a == b && ad == bd,
            (
                Target::Url {
                    url: a,
                    display: ad,
                },
                Target::Url {
                    url: b,
                    display: bd,
                },
            ) => a == b && ad == bd,
            (Target::System { tool: a }, Target::System { tool: b }) => a == b,
            _ => false,
        }
    }
}

impl Eq for Target {}

impl Hash for Target {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Target::Lnk { path, display, .. } => {
                path.hash(state);
                display.hash(state);
            }
            Target::Appx { aumid, display } => {
                aumid.hash(state);
                display.hash(state);
            }
            Target::File { path, display } => {
                path.hash(state);
                display.hash(state);
            }
            Target::Folder { path, display } => {
                path.hash(state);
                display.hash(state);
            }
            Target::Url { url, display } => {
                url.hash(state);
                display.hash(state);
            }
            Target::System { tool } => tool.hash(state),
        }
    }
}

/// 对目标的显示设置。值为 `None` 的字段表示"用目标本身的默认值"。
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Display {
    pub name: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub run_as_admin: bool,
    pub args: Option<String>,
    pub working_dir: Option<String>,
}

/// 系统工具分页里的十五项，见方案 4.6。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemTool {
    ThisPc,
    RecycleBin,
    Settings,
    ControlPanel,
    TaskManager,
    Lock,
    Sleep,
    Shutdown,
    Reboot,
    Logoff,
    Hibernate,
    Run,
    NetworkConnections,
    ShowDesktop,
    EmptyRecycleBin,
}

impl SystemTool {
    /// 全部十五项，顺序与方案 4.6 的表格一致。
    pub const ALL: [SystemTool; 15] = [
        SystemTool::ThisPc,
        SystemTool::RecycleBin,
        SystemTool::Settings,
        SystemTool::ControlPanel,
        SystemTool::TaskManager,
        SystemTool::Lock,
        SystemTool::Sleep,
        SystemTool::Shutdown,
        SystemTool::Reboot,
        SystemTool::Logoff,
        SystemTool::Hibernate,
        SystemTool::Run,
        SystemTool::NetworkConnections,
        SystemTool::ShowDesktop,
        SystemTool::EmptyRecycleBin,
    ];

    /// 是否默认勾选。方案 4.6 表里没标"可选"的九项默认启用，其余六项默认关。
    /// 用排除法：将来新增的工具默认启用。
    pub fn is_default_enabled(self) -> bool {
        !matches!(
            self,
            SystemTool::Logoff
                | SystemTool::Hibernate
                | SystemTool::Run
                | SystemTool::NetworkConnections
                | SystemTool::ShowDesktop
                | SystemTool::EmptyRecycleBin
        )
    }

    /// 执行前要不要程序自己弹确认框。关机、重启、注销要确认；
    /// 清空回收站用的是系统自己的确认框，不算在内。
    pub fn needs_confirmation(self) -> bool {
        matches!(
            self,
            SystemTool::Shutdown | SystemTool::Reboot | SystemTool::Logoff
        )
    }

    /// 是不是纯动作类工具：没有对应的 shell 对象，取不到系统图标，
    /// 界面对这几类画矢量图标。与平台层图标提取返回空的那一组一致。
    pub fn is_action_only(self) -> bool {
        matches!(
            self,
            SystemTool::Lock
                | SystemTool::Sleep
                | SystemTool::Shutdown
                | SystemTool::Reboot
                | SystemTool::Logoff
                | SystemTool::Hibernate
        )
    }

    /// 界面上显示的中文名。
    pub fn display_name(self) -> &'static str {
        match self {
            SystemTool::ThisPc => "此电脑",
            SystemTool::RecycleBin => "回收站",
            SystemTool::Settings => "设置",
            SystemTool::ControlPanel => "控制面板",
            SystemTool::TaskManager => "任务管理器",
            SystemTool::Lock => "锁定",
            SystemTool::Sleep => "睡眠",
            SystemTool::Shutdown => "关机",
            SystemTool::Reboot => "重启",
            SystemTool::Logoff => "注销",
            SystemTool::Hibernate => "休眠",
            SystemTool::Run => "运行",
            SystemTool::NetworkConnections => "网络连接",
            SystemTool::ShowDesktop => "显示桌面",
            SystemTool::EmptyRecycleBin => "清空回收站",
        }
    }

    /// 稳定的字符串键，与 serde 的 `snake_case` 名一致。导入匹配时用。
    pub fn as_key(self) -> &'static str {
        match self {
            SystemTool::ThisPc => "this_pc",
            SystemTool::RecycleBin => "recycle_bin",
            SystemTool::Settings => "settings",
            SystemTool::ControlPanel => "control_panel",
            SystemTool::TaskManager => "task_manager",
            SystemTool::Lock => "lock",
            SystemTool::Sleep => "sleep",
            SystemTool::Shutdown => "shutdown",
            SystemTool::Reboot => "reboot",
            SystemTool::Logoff => "logoff",
            SystemTool::Hibernate => "hibernate",
            SystemTool::Run => "run",
            SystemTool::NetworkConnections => "network_connections",
            SystemTool::ShowDesktop => "show_desktop",
            SystemTool::EmptyRecycleBin => "empty_recycle_bin",
        }
    }
}

impl Target {
    /// 该目标的显示设置。系统工具没有显示设置，返回 `None`。
    pub fn display(&self) -> Option<&Display> {
        match self {
            Target::Lnk { display, .. }
            | Target::Appx { display, .. }
            | Target::File { display, .. }
            | Target::Folder { display, .. }
            | Target::Url { display, .. } => Some(display),
            Target::System { .. } => None,
        }
    }

    /// 可变的显示设置。系统工具没有显示设置，返回 `None`。
    pub fn display_mut(&mut self) -> Option<&mut Display> {
        match self {
            Target::Lnk { display, .. }
            | Target::Appx { display, .. }
            | Target::File { display, .. }
            | Target::Folder { display, .. }
            | Target::Url { display, .. } => Some(display),
            Target::System { .. } => None,
        }
    }

    /// 不考虑用户显示覆盖时，目标自带的名称。
    ///
    /// 快捷方式与文件取路径末段（快捷方式再去掉 `.lnk`），商店应用取 `!` 后的应用段，
    /// 网址取 URL 本身，系统工具取中文名。这些只是兜底，真实显示名以扫描名和
    /// [`Target::display_name`] 为准。
    pub fn default_display_name(&self) -> String {
        match self {
            Target::Lnk { path, .. } => Path::new(path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
            Target::Appx { aumid, .. } => aumid
                .rsplit('!')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(aumid)
                .to_owned(),
            Target::File { path, .. } | Target::Folder { path, .. } => Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
            Target::Url { url, .. } => url.clone(),
            Target::System { tool } => tool.display_name().to_owned(),
        }
    }

    /// 最终显示名：用户的显示覆盖优先，其次扫描名，最后用目标自带的默认名。
    pub fn display_name<'a>(&'a self, scanned: Option<&'a str>) -> String {
        if let Some(overridden) = self.display().and_then(|d| d.name.as_deref()) {
            return overridden.to_owned();
        }
        match scanned {
            Some(name) => name.to_owned(),
            None => self.default_display_name(),
        }
    }

    /// 目标的标识键。导入布局时靠它匹配当前机器的应用库：键相同就视为同一目标。
    ///
    /// Windows 路径不区分大小写，两种斜杠等价，所以路径先统一小写和分隔符再进键。
    pub fn identity_key(&self) -> String {
        match self {
            Target::Lnk { path, .. } => format!("lnk\0{}", normalize_path(path)),
            Target::Appx { aumid, .. } => format!("appx\0{}", aumid.trim().to_lowercase()),
            Target::File { path, .. } => format!("file\0{}", normalize_path(path)),
            Target::Folder { path, .. } => format!("folder\0{}", normalize_path(path)),
            Target::Url { url, .. } => format!("url\0{}", url.trim().to_lowercase()),
            Target::System { tool } => format!("system\0{}", tool.as_key()),
        }
    }
}

/// Windows 路径的比较用键：小写，正斜杠统一成反斜杠。
pub(crate) fn normalize_path(path: &str) -> String {
    path.trim().to_lowercase().replace('/', "\\")
}

/// 当前数据格式的最新版本。两个 JSON 文件共用一个版本号。
pub const LATEST_SCHEMA_VERSION: u32 = 1;

/// 一个分页。`entries` 只存条目 ID，条目本体在 [`Layout::entries`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    pub entries: Vec<String>,
}

/// 一个条目：分页里指向某个目标的引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub target: String,
}

/// 面板的展示状态，存在布局文件里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    pub tab_bar: TabBarPos,
    pub icon_size: u32,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            tab_bar: TabBarPos::Top,
            icon_size: 64,
        }
    }
}

/// 标签栏的位置，见方案 4.2。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPos {
    #[default]
    Top,
    Left,
}

/// 布局数据：分页、条目、目标与面板状态，对应 `layout.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub schema_version: u32,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub entries: HashMap<String, Entry>,
    #[serde(default)]
    pub targets: HashMap<String, Target>,
    #[serde(default)]
    pub hidden_targets: Vec<String>,
    #[serde(default)]
    pub panel: Panel,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            schema_version: LATEST_SCHEMA_VERSION,
            tabs: Vec::new(),
            entries: HashMap::new(),
            targets: HashMap::new(),
            hidden_targets: Vec::new(),
            panel: Panel::default(),
        }
    }
}

impl Layout {
    pub fn find_tab(&self, tab_id: &str) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == tab_id)
    }

    pub fn find_tab_mut(&mut self, tab_id: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == tab_id)
    }

    /// 所有分页里引用到的条目 ID。不在里面的条目是无人引用的孤儿。
    pub fn referenced_entry_ids(&self) -> HashSet<&str> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.entries.iter().map(String::as_str))
            .collect()
    }

    /// 被分页里的条目指向的目标 ID。悬空的条目（指向的目标不存在）不参与。
    pub fn referenced_target_ids(&self) -> HashSet<&str> {
        let referenced_entries = self.referenced_entry_ids();
        self.entries
            .iter()
            .filter(|(id, _)| referenced_entries.contains(id.as_str()))
            .map(|(_, entry)| entry.target.as_str())
            .collect()
    }

    /// 该目标有没有被任何分页里的条目引用。
    pub fn is_target_in_tabs(&self, target_id: &str) -> bool {
        self.referenced_target_ids().contains(target_id)
    }

    /// 该目标是不是在应用库里被手动隐藏了。
    pub fn is_target_hidden(&self, target_id: &str) -> bool {
        self.hidden_targets.iter().any(|id| id == target_id)
    }
}

/// 全局热键的组合。`key` 是主键名，例如 `Space`、`A`、`F2`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: String,
}

impl Default for Hotkey {
    fn default() -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: "Space".to_owned(),
        }
    }
}

impl Hotkey {
    /// 给用户看的写法，例如 `Ctrl+Alt+Space`。
    pub fn to_display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        parts.push(&self.key);
        parts.join("+")
    }
}

/// 界面语言。默认跟随系统。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    ZhCn,
    En,
}

/// 主题。默认跟随系统深浅色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// 面板背景材质。`FollowSystem` 表示按系统版本自动选择（Win11 22621 及以上用
/// Mica，其余不用系统背景），见方案 5。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    FollowSystem,
    Mica,
    Acrylic,
    Solid,
}

/// 屏幕边缘热区的位置，见方案 4.1。默认顶边中央。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotzonePosition {
    #[default]
    TopCenter,
    LeftCenter,
    RightCenter,
    BottomCenter,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// 关闭热区，只留热键与托盘
    Off,
}

/// 图标大小的固定四档（逻辑像素）。设置气泡只允许在这四档里选（2026-12-25 拍板）。
pub const ICON_SIZE_STEPS: [u32; 4] = [32, 48, 64, 96];

/// 把任意输入收敛到最近的档位。设置里的 `icon_size` 是自由 `u32`，历史文件里
/// 改坏过的值、界面外传入的值都由这里兜底落回合法档；取整时平手归较小的档。
pub fn nearest_icon_size(value: i32) -> u32 {
    let value = value.max(0);
    ICON_SIZE_STEPS
        .iter()
        .copied()
        .min_by_key(|&step| step.abs_diff(value as u32))
        .unwrap_or(64)
}

/// 配色家族（2026-12-25 拍板：单选全局方案）。settings 只存所选家族。
/// 前四套是原创家族，各有亮暗两组，用哪组由 `theme` 三值（跟随系统/浅色/深色）决定；
/// 后八套照搬 BairesDev AI Colors，各只有本色一组（见 [`SITE_TABLE`]）。
/// 顺序即设置页色卡的顺序
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorFamily {
    #[default]
    Blue,
    Purple,
    Green,
    Orange,
    Sweden,
    NavyBlush,
    Turquoise,
    Autumn,
    Cyberpunk,
    HackerNews,
    Sapphire,
    Lavender,
}

impl ColorFamily {
    /// 全部家族，设置气泡色卡的顺序。
    pub const ALL: [ColorFamily; 12] = [
        ColorFamily::Blue,
        ColorFamily::Purple,
        ColorFamily::Green,
        ColorFamily::Orange,
        ColorFamily::Sweden,
        ColorFamily::NavyBlush,
        ColorFamily::Turquoise,
        ColorFamily::Autumn,
        ColorFamily::Cyberpunk,
        ColorFamily::HackerNews,
        ColorFamily::Sapphire,
        ColorFamily::Lavender,
    ];

    /// 家族显示名（色卡标签）。
    pub fn display_name(self) -> &'static str {
        match self {
            ColorFamily::Blue => "苹果蓝",
            ColorFamily::Purple => "紫丁香",
            ColorFamily::Green => "鼠尾草",
            ColorFamily::Orange => "琥珀橙",
            ColorFamily::Sweden => "北欧蓝",
            ColorFamily::NavyBlush => "海军粉",
            ColorFamily::Turquoise => "青碧",
            ColorFamily::Autumn => "秋赭",
            ColorFamily::Cyberpunk => "霓虹",
            ColorFamily::HackerNews => "炭橙",
            ColorFamily::Sapphire => "深蓝",
            ColorFamily::Lavender => "暗紫",
        }
    }
}

/// 一套主题的全部 15 个颜色 token，`#RRGGBB`（不透明）或 `#RRGGBBAA` 字符串。
/// 色值只在 [`THEME_TABLE`] 与 [`SITE_TABLE`] 里，换色值不碰界面文件
#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    pub panel_bg: &'static str,
    pub window_bg: &'static str,
    pub menu_bg: &'static str,
    pub button: &'static str,
    pub selected_bg: &'static str,
    pub tile: &'static str,
    pub hover: &'static str,
    pub accent: &'static str,
    pub primary_bg: &'static str,
    pub on_primary: &'static str,
    pub text: &'static str,
    pub text_dim: &'static str,
    pub border: &'static str,
    pub danger: &'static str,
    pub warning: &'static str,
}

/// 原创四家族 × 亮暗 = 8 组色值。
///
/// 前四家族是 2026-12-25 拍板的主题规格。蓝家族就是旧版苹果系的色值原样：老用户升级后
/// 外观零变化。其余家族照规格换 accent/primary-bg 与中性色；语义色策略：danger 全家族
/// 保持苹果红（红=危险的跨家族不变式），warning 仅强调色是橙/红的家族换苹果黄
/// （避让同相的 accent）。
///
/// 原站精选的八套不在这张表里，见 [`SITE_TABLE`]
const THEME_TABLE: [((ColorFamily, bool), ThemeTokens); 8] = [
    (
        (ColorFamily::Blue, false),
        ThemeTokens {
            panel_bg: "#f5f5f7",
            window_bg: "#ffffff",
            menu_bg: "#ffffff",
            button: "#ffffff",
            selected_bg: "#0000001f",
            tile: "#00000012",
            hover: "#0000000a",
            accent: "#0066cc",
            primary_bg: "#0066cc",
            on_primary: "#ffffff",
            text: "#1d1d1f",
            text_dim: "#6e6e73",
            border: "#00000014",
            danger: "#d70015",
            warning: "#ff9500",
        },
    ),
    (
        (ColorFamily::Blue, true),
        ThemeTokens {
            panel_bg: "#272729cc",
            window_bg: "#323234",
            menu_bg: "#3a3a3c",
            button: "#ffffff14",
            selected_bg: "#ffffff2e",
            tile: "#ffffff14",
            hover: "#ffffff1f",
            accent: "#2997ff",
            primary_bg: "#0066cc",
            on_primary: "#ffffff",
            text: "#f5f5f7",
            text_dim: "#a1a1a6",
            border: "#ffffff1f",
            danger: "#ff453a",
            warning: "#ff9f0a",
        },
    ),
    (
        (ColorFamily::Purple, false),
        ThemeTokens {
            panel_bg: "#f4f3f7",
            window_bg: "#fafafc",
            menu_bg: "#ffffff",
            button: "#ffffff",
            selected_bg: "#0000001f",
            tile: "#00000012",
            hover: "#0000000a",
            accent: "#af52de",
            primary_bg: "#af52de",
            on_primary: "#ffffff",
            text: "#1c1b21",
            text_dim: "#6d6c76",
            border: "#00000014",
            danger: "#d70015",
            warning: "#ff9500",
        },
    ),
    (
        (ColorFamily::Purple, true),
        ThemeTokens {
            panel_bg: "#1d1b22cc",
            window_bg: "#262329",
            menu_bg: "#312d36",
            button: "#ffffff14",
            selected_bg: "#ffffff2e",
            tile: "#ffffff14",
            hover: "#ffffff1f",
            accent: "#bf5af2",
            primary_bg: "#af52de",
            on_primary: "#ffffff",
            text: "#f5f4f8",
            text_dim: "#a5a3ae",
            border: "#ffffff1f",
            danger: "#ff453a",
            warning: "#ff9f0a",
        },
    ),
    (
        (ColorFamily::Green, false),
        ThemeTokens {
            panel_bg: "#f3f5f1",
            window_bg: "#fbfcfa",
            menu_bg: "#ffffff",
            button: "#ffffff",
            selected_bg: "#0000001f",
            tile: "#00000012",
            hover: "#0000000a",
            accent: "#248a3d",
            primary_bg: "#248a3d",
            on_primary: "#ffffff",
            text: "#1d1f1c",
            text_dim: "#6d716b",
            border: "#00000014",
            danger: "#d70015",
            warning: "#ff9500",
        },
    ),
    (
        (ColorFamily::Green, true),
        ThemeTokens {
            panel_bg: "#1e211ecc",
            window_bg: "#262a27",
            menu_bg: "#2e332e",
            button: "#ffffff14",
            selected_bg: "#ffffff2e",
            tile: "#ffffff14",
            hover: "#ffffff1f",
            accent: "#2fb457",
            primary_bg: "#248a3d",
            on_primary: "#ffffff",
            text: "#f4f6f2",
            text_dim: "#a2a7a0",
            border: "#ffffff1f",
            danger: "#ff453a",
            warning: "#ff9f0a",
        },
    ),
    (
        (ColorFamily::Orange, false),
        ThemeTokens {
            panel_bg: "#f5f2ee",
            window_bg: "#fefdfc",
            menu_bg: "#ffffff",
            button: "#ffffff",
            selected_bg: "#0000001f",
            tile: "#00000012",
            hover: "#0000000a",
            accent: "#c93400",
            primary_bg: "#c93400",
            on_primary: "#ffffff",
            text: "#201d1a",
            text_dim: "#716c66",
            border: "#00000014",
            danger: "#d70015",
            warning: "#ffcc00",
        },
    ),
    (
        (ColorFamily::Orange, true),
        ThemeTokens {
            panel_bg: "#25211ecc",
            window_bg: "#302c27",
            menu_bg: "#3a352f",
            button: "#ffffff14",
            selected_bg: "#ffffff2e",
            tile: "#ffffff14",
            hover: "#ffffff1f",
            accent: "#e07f1f",
            primary_bg: "#c93400",
            on_primary: "#ffffff",
            text: "#f5f3f0",
            text_dim: "#a5a19b",
            border: "#ffffff1f",
            danger: "#ff453a",
            warning: "#ffd60a",
        },
    ),
];

/// 按（配色家族, 亮暗）取一组 token。原创四套查 [`THEME_TABLE`]；原站八套查
/// [`SITE_TABLE`]，只有本色一组，不看 `dark`。查不到（不可能的组合）时回蓝家族兜底。
pub fn theme_tokens(family: ColorFamily, dark: bool) -> ThemeTokens {
    if let Some((_, site)) = site_palette(family) {
        return site_tokens(family, site);
    }
    THEME_TABLE
        .iter()
        .find(|(key, _)| *key == (family, dark))
        .map(|(_, tokens)| *tokens)
        .unwrap_or_else(|| {
            THEME_TABLE
                .iter()
                .find(|(key, _)| *key == (ColorFamily::Blue, dark))
                .map(|(_, tokens)| *tokens)
                .expect("蓝家族的两个变体必须常在表里")
        })
}

/// 参考站（BairesDev AI Colors）的一套配色。原站每套只给五个裸色值、不分亮暗，
/// 照原样保存（顺序同原站，色卡照此显示），再标出其中当强调色的那一个
struct SitePalette {
    colors: [&'static str; 5],
    /// 当强调色的那个色在 `colors` 里的下标：五个里压在底色上看得清的那个
    accent: usize,
    /// 强调色块上的字与记号（主按钮文字、勾选框勾号、开关圆点）：强调色偏亮时用深色
    on_primary: &'static str,
    /// 本色的底是暗的。原站的八套只有本色一组，界面的亮暗细节由它定，不跟主题三值
    dark: bool,
}

/// 原站精选的八套，底色都是原站的第一个色，顺序同 [`ColorFamily::ALL`] 的后八项。
/// 2026-12-27 用户要求完全照原站的色值：此前把每套稀释成"苹果灰白掺一点色调"的亮暗两组，
/// 切换配色看不出变化（底色都是近白或近黑，只有强调色在变）
static SITE_TABLE: [(ColorFamily, SitePalette); 8] = [
    (
        ColorFamily::Sweden,
        SitePalette {
            colors: ["#f5f5f5", "#005b99", "#4e88ca", "#ffd700", "#e9aa2b"],
            accent: 1,
            on_primary: "#ffffff",
            dark: false,
        },
    ),
    (
        ColorFamily::NavyBlush,
        SitePalette {
            colors: ["#f2f2f2", "#2c3e50", "#57687c", "#f7cac9", "#926b6a"],
            accent: 2,
            on_primary: "#ffffff",
            dark: false,
        },
    ),
    (
        ColorFamily::Turquoise,
        SitePalette {
            colors: ["#e0f2f1", "#26a69a", "#408d86", "#80cbc4", "#43a49b"],
            accent: 2,
            on_primary: "#ffffff",
            dark: false,
        },
    ),
    (
        ColorFamily::Autumn,
        SitePalette {
            colors: ["#f7e1b8", "#8b4513", "#61300d", "#ff672a", "#ff7a45"],
            accent: 1,
            on_primary: "#ffffff",
            dark: false,
        },
    ),
    (
        ColorFamily::Cyberpunk,
        SitePalette {
            colors: ["#0f0f0f", "#ff6b6b", "#dd4d51", "#00ffff", "#00999b"],
            accent: 1,
            on_primary: "#1d1d1f",
            dark: true,
        },
    ),
    (
        ColorFamily::HackerNews,
        SitePalette {
            colors: ["#1d1f21", "#ff6600", "#ff983f", "#f5f5f5", "#929292"],
            accent: 1,
            on_primary: "#1d1d1f",
            dark: true,
        },
    ),
    (
        ColorFamily::Sapphire,
        SitePalette {
            colors: ["#0f1c2e", "#1f3a5f", "#4d648d", "#3d5a80", "#cee8ff"],
            accent: 4,
            on_primary: "#1d1d1f",
            dark: true,
        },
    ),
    (
        ColorFamily::Lavender,
        SitePalette {
            colors: ["#3b2d4d", "#7b4f8e", "#563763", "#b794c0", "#895896"],
            accent: 3,
            on_primary: "#1d1d1f",
            dark: true,
        },
    ),
];

fn site_palette(family: ColorFamily) -> Option<&'static (ColorFamily, SitePalette)> {
    SITE_TABLE.iter().find(|(found, _)| *found == family)
}

/// 原站给某套配色的五个色值（顺序同原站），设置页的色卡照它显示。
/// 原创四套不是从原站来的，返回 `None`
pub fn source_colors(family: ColorFamily) -> Option<[&'static str; 5]> {
    site_palette(family).map(|(_, site)| site.colors)
}

/// 某套配色实际以亮还是暗的面貌出现：主题三值只对各有亮暗两组的原创四套生效，
/// 原站八套固定是本色
pub fn resolves_dark(family: ColorFamily, theme_dark: bool) -> bool {
    match site_palette(family) {
        Some((_, site)) => site.dark,
        None => theme_dark,
    }
}

/// 原站的一套落成 15 个 token：三个底色与强调色逐字取原站色值。原站不给文字色
/// （它自己的预览也用近黑近白），文字、叠加层与语义色按本色亮暗取全局的中性两套
const fn site_tokens(family: ColorFamily, site: &SitePalette) -> ThemeTokens {
    let background = site.colors[0];
    let accent = site.colors[site.accent];
    // warning 仅强调色是橙/红的家族换苹果黄（避让同相的 accent），与原创四套同一策略
    let warm = matches!(
        family,
        ColorFamily::Autumn | ColorFamily::Cyberpunk | ColorFamily::HackerNews
    );
    let (text, text_dim, danger, warning) = if site.dark {
        (
            "#f5f5f7",
            "#a1a1a6",
            "#ff453a",
            if warm { "#ffd60a" } else { "#ff9f0a" },
        )
    } else {
        (
            "#1d1d1f",
            "#6e6e73",
            "#d70015",
            if warm { "#ffcc00" } else { "#ff9500" },
        )
    };
    let (button, selected_bg, tile, hover, border) = if site.dark {
        (
            "#ffffff14",
            "#ffffff2e",
            "#ffffff14",
            "#ffffff1f",
            "#ffffff1f",
        )
    } else {
        (
            "#ffffff",
            "#0000001f",
            "#00000012",
            "#0000000a",
            "#00000014",
        )
    };
    ThemeTokens {
        panel_bg: background,
        window_bg: background,
        menu_bg: background,
        button,
        selected_bg,
        tile,
        hover,
        accent,
        primary_bg: accent,
        on_primary: site.on_primary,
        text,
        text_dim,
        border,
        danger,
        warning,
    }
}

/// 设置数据，对应 `settings.json`。默认值全部来自方案 4.11、4.6 与任务拍板项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub schema_version: u32,
    pub language: Language,
    pub theme: Theme,
    /// 配色家族：蓝/紫/绿/橙。用亮变体还是暗变体由 `theme` 决定。
    /// 必须带 default：旧 settings.json 没有这个字段，缺了它 serde 直接拒绝会把
    /// 整个文件回默认（storage.rs 对缺字段的处理），加了 default 才是无损兼容
    #[serde(default)]
    pub color_family: ColorFamily,
    /// 图标档位，逻辑像素
    pub icon_size: u32,
    pub tab_bar: TabBarPos,
    pub background: Background,
    pub hotzone: HotzonePosition,
    /// 鼠标在热区停留多少毫秒触发
    pub hotzone_dwell_ms: u64,
    pub hotkey: Hotkey,
    /// 前台是全屏程序时热键是否照常响应
    pub hotkey_in_fullscreen: bool,
    /// 热区是否只放在主屏
    pub hotzone_primary_only: bool,
    /// 全屏例外名单：这些前台进程即使全屏也不暂停热区与热键
    pub fullscreen_exclusions: Vec<String>,
    pub autostart: bool,
    /// 是否在通知区域显示托盘图标。必须带默认值而且默认是开：0.1.1 及更早的
    /// settings.json 没有这个字段，那时托盘图标总是显示的
    #[serde(default = "tray_icon_by_default")]
    pub tray_icon: bool,
    pub auto_update: bool,
    /// 退出时是否恢复桌面图标（开关本身是"隐藏桌面图标"）
    pub hide_desktop_icons: bool,
    /// 应用库的过滤规则（卸载、帮助、许可证等关键词）是否启用
    pub library_filter_enabled: bool,
    /// 系统工具分页里勾选的工具
    pub enabled_tools: Vec<SystemTool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: LATEST_SCHEMA_VERSION,
            language: Language::System,
            theme: Theme::System,
            color_family: ColorFamily::default(),
            icon_size: 64,
            tab_bar: TabBarPos::Top,
            background: Background::FollowSystem,
            hotzone: HotzonePosition::TopCenter,
            hotzone_dwell_ms: 200,
            hotkey: Hotkey::default(),
            hotkey_in_fullscreen: false,
            hotzone_primary_only: false,
            fullscreen_exclusions: Vec::new(),
            autostart: true,
            tray_icon: true,
            auto_update: true,
            hide_desktop_icons: false,
            library_filter_enabled: true,
            enabled_tools: SystemTool::ALL
                .iter()
                .copied()
                .filter(|tool| tool.is_default_enabled())
                .collect(),
        }
    }
}

/// `Settings::tray_icon` 在文件里缺这个字段时的取值。
fn tray_icon_by_default() -> bool {
    true
}

impl Settings {
    /// 把设置里的面板项同步进布局的 `panel`。这两个文件各存一份同样的信息，
    /// 以设置为准，保存布局前由应用层调用此方法保持一致。
    pub fn sync_panel(&self, panel: &mut Panel) {
        panel.tab_bar = self.tab_bar;
        panel.icon_size = self.icon_size;
    }

    /// 某项系统工具是否勾选。
    pub fn is_tool_enabled(&self, tool: SystemTool) -> bool {
        self.enabled_tools.contains(&tool)
    }

    /// 勾选或取消一项系统工具。`enabled_tools` 向量本身就是系统工具分页里
    /// 从左到右、从上到下的显示顺序：新勾选的工具追加到末尾，取消勾选移除后
    /// 其余工具的相对顺序不动。
    /// 0.1.1 及更早保存的列表是枚举顺序的子集，原样显示即为兼容。
    pub fn set_tool_enabled(&mut self, tool: SystemTool, enabled: bool) {
        if enabled {
            // 已启用时不动，避免重复项
            if !self.enabled_tools.contains(&tool) {
                self.enabled_tools.push(tool);
            }
        } else {
            self.enabled_tools.retain(|t| *t != tool);
        }
    }

    /// 拖动排序：把一项已勾选的工具移到 `to_index`。语义与
    /// [`icondock_core::layout_ops::move_entry`](crate::layout_ops::move_entry) 完全相同：
    /// 先把该项从向量里移除，再 `insert(min(to_index, 移除后的长度))`，越界贴着末尾。
    /// 工具没勾选时什么都不做返回 `false`；顺序没变（落回原位）也返回 `false`，
    /// 变了返回 `true`（调用方只在 `true` 时保存设置）。
    pub fn move_tool(&mut self, tool: SystemTool, to_index: usize) -> bool {
        let Some(from) = self.enabled_tools.iter().position(|t| *t == tool) else {
            return false;
        };
        self.enabled_tools.remove(from);
        let to = to_index.min(self.enabled_tools.len());
        self.enabled_tools.insert(to, tool);
        from != to
    }
}

/// 短 ID 生成器，产生 `t-1a2b`、`e-0034`、`tab-9f00` 这样的 ID。
///
/// - 短：4 位十六进制，加上前缀一共 6 个字符，JSON 里不占地方。
/// - 同一次操作内不冲突：计数器递增，生成后还能用 `is_taken` 查重，撞了就继续找。
/// - 稳定：前缀固定、形状固定；种子取进程启动时刻，跨运行基本不与旧数据重复，
///   万一撞上由 `is_taken` 兜底。不追求加密随机。
#[derive(Debug, Clone)]
pub struct IdGenerator {
    seed: u16,
    counter: u32,
}

impl IdGenerator {
    /// 用当前时刻做种子的生成器。
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        Self::with_seed(nanos as u16)
    }

    /// 指定种子的生成器，测试里用它得到确定结果。
    pub fn with_seed(seed: u16) -> Self {
        Self { seed, counter: 0 }
    }

    /// 生成下一个 ID。`is_taken` 返回 true 表示这个 ID 已经被占用，继续找下一个。
    pub fn next_id(&mut self, prefix: &str, is_taken: impl Fn(&str) -> bool) -> String {
        loop {
            self.counter = self.counter.wrapping_add(1);
            // 低 16 位构成 4 位十六进制；计数器是 32 位，走完整个 16 位空间才会绕圈
            let value = u32::from(self.seed).wrapping_add(self.counter) as u16;
            let id = format!("{prefix}-{value:04x}");
            if !is_taken(&id) {
                return id;
            }
        }
    }
}

impl Default for IdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 设计文档 6.2 的 JSON 示例，原样照抄，形状不能变。
    const SAMPLE: &str = r#"{
      "schema_version": 1,
      "tabs": [
        {
          "id": "tab-7f3a",
          "name": "办公",
          "entries": ["e-001", "e-002"]
        }
      ],
      "entries": {
        "e-001": { "target": "t-9c1d" },
        "e-002": { "target": "t-4b2e" }
      },
      "targets": {
        "t-9c1d": {
          "kind": "lnk",
          "path": "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\foo.lnk",
          "display": { "name": null, "icon": null, "run_as_admin": false, "args": null, "working_dir": null }
        },
        "t-4b2e": { "kind": "appx", "aumid": "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "display": {} },
        "t-7a10": { "kind": "url", "url": "https://example.com", "display": {} },
        "t-c020": { "kind": "system", "tool": "this_pc" }
      },
      "hidden_targets": ["t-55aa"],
      "panel": { "tab_bar": "top", "icon_size": 64 }
    }"#;

    #[test]
    fn layout_parses_the_design_sample_and_round_trips() {
        let layout: Layout = serde_json::from_str(SAMPLE).expect("6.2 示例应当能解析");
        assert_eq!(layout.schema_version, 1);
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].id, "tab-7f3a");
        assert_eq!(layout.tabs[0].entries, vec!["e-001", "e-002"]);
        assert_eq!(layout.entries["e-001"].target, "t-9c1d");
        assert_eq!(layout.targets.len(), 4);
        // display 两种写法（显式 null 与 {}）都应得到全默认
        assert_eq!(
            layout.targets["t-4b2e"],
            Target::Appx {
                aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned(),
                display: Display::default(),
            }
        );
        assert_eq!(
            layout.targets["t-c020"],
            Target::System {
                tool: SystemTool::ThisPc,
            }
        );
        assert_eq!(layout.hidden_targets, vec!["t-55aa"]);
        assert_eq!(
            layout.panel,
            Panel {
                tab_bar: TabBarPos::Top,
                icon_size: 64,
            }
        );

        // 往返：序列化后再读回应当相等
        let json = serde_json::to_string(&layout).expect("序列化不应失败");
        let again: Layout = serde_json::from_str(&json).expect("往返应当能解析");
        assert_eq!(again, layout);
    }

    #[test]
    fn layout_defaults_are_current_version() {
        let layout = Layout::default();
        assert_eq!(layout.schema_version, LATEST_SCHEMA_VERSION);
        assert!(layout.tabs.is_empty());
        assert!(layout.entries.is_empty());
        assert!(layout.targets.is_empty());
        assert!(layout.hidden_targets.is_empty());
        assert_eq!(layout.panel, Panel::default());
        assert_eq!(layout.panel.icon_size, 64);
        assert_eq!(layout.panel.tab_bar, TabBarPos::Top);
    }

    #[test]
    fn reference_helpers_skip_dangling_entries() {
        let mut layout = Layout::default();
        layout.entries.insert(
            "e-live".to_owned(),
            Entry {
                target: "t-1".to_owned(),
            },
        );
        // 悬空条目：不在任何分页里
        layout.entries.insert(
            "e-orphan".to_owned(),
            Entry {
                target: "t-2".to_owned(),
            },
        );
        // 分页里的悬空条目：指向不存在的目标
        layout.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "a".to_owned(),
            entries: vec!["e-live".to_owned(), "e-dangling".to_owned()],
        });
        layout.targets.insert(
            "t-1".to_owned(),
            Target::System {
                tool: SystemTool::Lock,
            },
        );

        assert_eq!(
            layout.referenced_entry_ids(),
            HashSet::from(["e-live", "e-dangling"])
        );
        assert_eq!(layout.referenced_target_ids(), HashSet::from(["t-1"]));
        assert!(layout.is_target_in_tabs("t-1"));
        assert!(!layout.is_target_in_tabs("t-2"));
        assert!(!layout.is_target_in_tabs("t-missing"));
    }

    #[test]
    fn find_tab_helpers() {
        let mut layout = Layout::default();
        layout.tabs.push(Tab {
            id: "tab-1".to_owned(),
            name: "a".to_owned(),
            entries: Vec::new(),
        });
        assert_eq!(layout.find_tab("tab-1").map(|t| t.name.as_str()), Some("a"));
        assert!(layout.find_tab("tab-x").is_none());
        if let Some(tab) = layout.find_tab_mut("tab-1") {
            tab.name = "b".to_owned();
        }
        assert_eq!(layout.find_tab("tab-1").map(|t| t.name.as_str()), Some("b"));
    }

    #[test]
    fn settings_defaults_follow_the_spec() {
        let settings = Settings::default();
        assert_eq!(settings.schema_version, LATEST_SCHEMA_VERSION);
        assert_eq!(settings.language, Language::System);
        assert_eq!(settings.theme, Theme::System);
        assert_eq!(settings.icon_size, 64);
        assert_eq!(settings.tab_bar, TabBarPos::Top);
        assert_eq!(settings.background, Background::FollowSystem);
        assert_eq!(settings.hotzone, HotzonePosition::TopCenter);
        assert_eq!(settings.hotzone_dwell_ms, 200);
        assert_eq!(settings.hotkey, Hotkey::default());
        assert_eq!(settings.hotkey.to_display(), "Ctrl+Alt+Space");
        assert!(!settings.hotkey_in_fullscreen, "全屏时不放开热键");
        assert!(!settings.hotzone_primary_only, "热区不限主屏");
        assert!(settings.fullscreen_exclusions.is_empty());
        assert!(settings.autostart, "开机自启默认开");
        assert!(settings.auto_update, "自动更新默认开");
        assert!(!settings.hide_desktop_icons, "隐藏桌面图标默认关");
        assert!(settings.library_filter_enabled, "过滤规则默认开");
        // 默认启用九项：4.6 里没标"可选"的
        let enabled: Vec<SystemTool> = SystemTool::ALL
            .iter()
            .copied()
            .filter(|t| settings.is_tool_enabled(*t))
            .collect();
        let expected: Vec<SystemTool> = SystemTool::ALL
            .iter()
            .copied()
            .filter(|t| t.is_default_enabled())
            .collect();
        assert_eq!(enabled.len(), 9);
        assert_eq!(enabled, expected);
    }

    #[test]
    fn settings_tool_toggle_appends_new_tool_at_the_end() {
        let mut settings = Settings::default();
        assert!(!settings.is_tool_enabled(SystemTool::Logoff));
        settings.set_tool_enabled(SystemTool::Logoff, true);
        assert!(settings.is_tool_enabled(SystemTool::Logoff));
        // 新勾选的工具追加到末尾：enabled_tools 就是分页里的显示顺序，
        // 顺序跟着用户勾选的先后走，不再回 ALL 的位置
        let as_keys: Vec<&'static str> =
            settings.enabled_tools.iter().map(|t| t.as_key()).collect();
        assert_eq!(
            as_keys,
            vec![
                "this_pc",
                "recycle_bin",
                "settings",
                "control_panel",
                "task_manager",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
                "logoff",
            ]
        );

        // 再启用一项 ALL 里排在更前面的工具：仍然追加到末尾
        settings.set_tool_enabled(SystemTool::Hibernate, true);
        let as_keys: Vec<&'static str> =
            settings.enabled_tools.iter().map(|t| t.as_key()).collect();
        assert_eq!(
            as_keys,
            vec![
                "this_pc",
                "recycle_bin",
                "settings",
                "control_panel",
                "task_manager",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
                "logoff",
                "hibernate",
            ]
        );

        // 重复启用不产生重复项
        settings.set_tool_enabled(SystemTool::Logoff, true);
        assert_eq!(
            settings
                .enabled_tools
                .iter()
                .filter(|t| **t == SystemTool::Logoff)
                .count(),
            1
        );

        // 取消勾选：其余工具的相对顺序不动
        settings.set_tool_enabled(SystemTool::Logoff, false);
        settings.set_tool_enabled(SystemTool::Hibernate, false);
        let as_keys: Vec<&'static str> =
            settings.enabled_tools.iter().map(|t| t.as_key()).collect();
        assert_eq!(
            as_keys,
            vec![
                "this_pc",
                "recycle_bin",
                "settings",
                "control_panel",
                "task_manager",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
            ]
        );
        // 取消一个本来就没启用的也不出错
        settings.set_tool_enabled(SystemTool::Run, false);
        assert!(!settings.is_tool_enabled(SystemTool::Run));
    }

    #[test]
    fn settings_tool_reenable_appends_to_the_end() {
        let keys = |settings: &Settings| -> Vec<&'static str> {
            settings.enabled_tools.iter().map(|t| t.as_key()).collect()
        };
        let mut settings = Settings::default();

        // 取消一个排在中间的工具再勾回来：追加到末尾，不插回原位置
        settings.set_tool_enabled(SystemTool::TaskManager, false);
        settings.set_tool_enabled(SystemTool::TaskManager, true);
        assert_eq!(
            keys(&settings),
            vec![
                "this_pc",
                "recycle_bin",
                "settings",
                "control_panel",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
                "task_manager",
            ]
        );

        // 再勾一个 ALL 里排在最前面的：还是追加到末尾
        settings.set_tool_enabled(SystemTool::ThisPc, false);
        settings.set_tool_enabled(SystemTool::Logoff, true);
        settings.set_tool_enabled(SystemTool::ThisPc, true);
        assert_eq!(
            keys(&settings),
            vec![
                "recycle_bin",
                "settings",
                "control_panel",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
                "task_manager",
                "logoff",
                "this_pc",
            ]
        );
    }

    #[test]
    fn move_tool_reorders_with_move_entry_semantics() {
        let keys = |settings: &Settings| -> Vec<&'static str> {
            settings.enabled_tools.iter().map(|t| t.as_key()).collect()
        };
        // 造一份指定顺序的设置：列表顺序即分页显示顺序
        let with_order = |order: &[SystemTool]| Settings {
            enabled_tools: order.to_vec(),
            ..Settings::default()
        };
        let four = [
            SystemTool::ThisPc,
            SystemTool::TaskManager,
            SystemTool::Shutdown,
            SystemTool::Reboot,
        ];

        // 向前移：reboot 挪到最前
        let mut settings = with_order(&four);
        assert!(settings.move_tool(SystemTool::Reboot, 0));
        assert_eq!(
            keys(&settings),
            vec!["reboot", "this_pc", "task_manager", "shutdown"]
        );

        // 向后移：与 move_entry 同语义（先移除再插入），a 移到下标 3 → [b,c,d,a]
        let mut settings = with_order(&four);
        assert!(settings.move_tool(SystemTool::ThisPc, 3));
        assert_eq!(
            keys(&settings),
            vec!["task_manager", "shutdown", "reboot", "this_pc"]
        );

        // 越界贴着末尾
        let mut settings = with_order(&four);
        assert!(settings.move_tool(SystemTool::ThisPc, 99));
        assert_eq!(
            keys(&settings),
            vec!["task_manager", "shutdown", "reboot", "this_pc"]
        );

        // 移动没勾选的工具：什么都不改，返回 false
        let mut settings = with_order(&four);
        assert!(!settings.move_tool(SystemTool::Hibernate, 0));
        assert_eq!(
            keys(&settings),
            vec!["this_pc", "task_manager", "shutdown", "reboot"]
        );

        // 落回原位：顺序没变，返回 false
        let mut settings = with_order(&four);
        assert!(!settings.move_tool(SystemTool::Shutdown, 2));
        assert_eq!(
            keys(&settings),
            vec!["this_pc", "task_manager", "shutdown", "reboot"]
        );

        // 只有一项时怎么移都不变
        let mut settings = with_order(&[SystemTool::ThisPc]);
        assert!(!settings.move_tool(SystemTool::ThisPc, 0));
        assert!(!settings.move_tool(SystemTool::ThisPc, 5));
        assert_eq!(keys(&settings), vec!["this_pc"]);
    }

    #[test]
    fn settings_round_trip_keeps_tool_order() {
        let mut settings = Settings::default();
        // 拖出一个与枚举顺序不同的顺序：reboot 挪到最前、task_manager 挪到末尾
        assert!(settings.move_tool(SystemTool::Reboot, 0));
        assert!(settings.move_tool(SystemTool::TaskManager, 99));
        let json = serde_json::to_string(&settings).expect("序列化不应失败");
        let again: Settings = serde_json::from_str(&json).expect("往返应当能解析");
        assert_eq!(
            again.enabled_tools, settings.enabled_tools,
            "顺序应当原样往返"
        );
        assert_eq!(again, settings);
    }

    #[test]
    fn settings_disabling_one_tool_leaves_the_others_in_place() {
        let mut settings = Settings::default();
        settings.set_tool_enabled(SystemTool::TaskManager, false);
        let keys: Vec<&'static str> = settings.enabled_tools.iter().map(|t| t.as_key()).collect();
        assert_eq!(
            keys,
            vec![
                "this_pc",
                "recycle_bin",
                "settings",
                "control_panel",
                "lock",
                "sleep",
                "shutdown",
                "reboot",
            ]
        );
        assert!(!settings.is_tool_enabled(SystemTool::TaskManager));
    }

    #[test]
    fn identity_key_ignores_case_whitespace_and_slash_direction() {
        let lnk = |path: &str| Target::Lnk {
            path: path.to_owned(),
            display: Display::default(),
            resolved: None,
        };
        let canonical = lnk(r"C:\Users\Me\App.lnk").identity_key();
        assert_eq!(lnk(r"c:/users/me/app.lnk").identity_key(), canonical);
        assert_eq!(lnk(r"  C:\Users\Me\App.lnk ").identity_key(), canonical);
        // 键里要有规范化之后的路径本身，所以路径不同的两个快捷方式不是同一个目标
        assert_eq!(canonical, "lnk\0c:\\users\\me\\app.lnk");
        assert_ne!(lnk(r"C:\Users\Me\Other.lnk").identity_key(), canonical);

        // 路径相同但类型不同，不是同一个目标；文件与文件夹的键同样带着规范化的路径
        let file = Target::File {
            path: r"C:\Users\Me\App.lnk".to_owned(),
            display: Display::default(),
        };
        assert_ne!(file.identity_key(), canonical);
        assert_eq!(file.identity_key(), "file\0c:\\users\\me\\app.lnk");
        let folder = Target::Folder {
            path: " D:/Tools/IconDock ".to_owned(),
            display: Display::default(),
        };
        assert_eq!(folder.identity_key(), "folder\0d:\\tools\\icondock");
    }

    #[test]
    fn settings_sync_panel_updates_layout() {
        let mut settings = Settings::default();
        let mut panel = Panel {
            tab_bar: TabBarPos::Left,
            icon_size: 32,
        };
        settings.sync_panel(&mut panel);
        assert_eq!(panel.tab_bar, TabBarPos::Top);
        assert_eq!(panel.icon_size, 64);

        settings.tab_bar = TabBarPos::Left;
        settings.icon_size = 96;
        settings.sync_panel(&mut panel);
        assert_eq!(panel.tab_bar, TabBarPos::Left);
        assert_eq!(panel.icon_size, 96);
    }

    #[test]
    fn settings_round_trips() {
        let settings = Settings::default();
        let json = serde_json::to_string(&settings).expect("序列化不应失败");
        let again: Settings = serde_json::from_str(&json).expect("往返应当能解析");
        assert_eq!(again, settings);
    }

    #[test]
    fn system_tool_default_enabled_covers_all_fifteen() {
        for tool in SystemTool::ALL {
            let default_on = matches!(
                tool,
                SystemTool::ThisPc
                    | SystemTool::RecycleBin
                    | SystemTool::Settings
                    | SystemTool::ControlPanel
                    | SystemTool::TaskManager
                    | SystemTool::Lock
                    | SystemTool::Sleep
                    | SystemTool::Shutdown
                    | SystemTool::Reboot
            );
            assert_eq!(
                tool.is_default_enabled(),
                default_on,
                "{} 的默认启用判定不对",
                tool.as_key()
            );
        }
    }

    #[test]
    fn only_shutdown_reboot_logoff_need_confirmation() {
        for tool in SystemTool::ALL {
            let needs = matches!(
                tool,
                SystemTool::Shutdown | SystemTool::Reboot | SystemTool::Logoff
            );
            assert_eq!(
                tool.needs_confirmation(),
                needs,
                "{} 的确认判定不对",
                tool.as_key()
            );
        }
    }

    #[test]
    fn display_names_are_distinct_and_non_empty() {
        let mut seen = HashSet::new();
        for tool in SystemTool::ALL {
            let name = tool.display_name();
            assert!(!name.is_empty(), "{} 的显示名不能为空", tool.as_key());
            assert!(seen.insert(name), "显示名重复：{name}");
        }
    }

    #[test]
    fn as_key_matches_the_serde_name() {
        for tool in SystemTool::ALL {
            let serde_name = serde_json::to_value(tool)
                .expect("序列化不应失败")
                .as_str()
                .expect("枚举序列化成字符串")
                .to_owned();
            assert_eq!(
                tool.as_key(),
                serde_name,
                "{} 的键与 serde 名不一致",
                serde_name
            );
        }
    }

    #[test]
    fn target_display_accessors() {
        let mut lnk = Target::Lnk {
            path: "C:\\a.lnk".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        assert!(lnk.display().is_some());
        if let Some(display) = lnk.display_mut() {
            display.run_as_admin = true;
        }
        assert!(lnk.display().expect("应有 display").run_as_admin);

        let system = Target::System {
            tool: SystemTool::Lock,
        };
        assert!(system.display().is_none());
    }

    #[test]
    fn default_display_names() {
        let lnk = Target::Lnk {
            path: "C:\\dir\\记事本.lnk".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        assert_eq!(lnk.default_display_name(), "记事本");

        let appx = Target::Appx {
            aumid: "Vendor.App_8wekyb3d8bbwe!App".to_owned(),
            display: Display::default(),
        };
        assert_eq!(appx.default_display_name(), "App");

        let file = Target::File {
            path: "C:\\dir\\报告.docx".to_owned(),
            display: Display::default(),
        };
        assert_eq!(file.default_display_name(), "报告.docx");

        let folder = Target::Folder {
            path: "C:\\工作目录".to_owned(),
            display: Display::default(),
        };
        assert_eq!(folder.default_display_name(), "工作目录");

        let url = Target::Url {
            url: "https://example.com".to_owned(),
            display: Display::default(),
        };
        assert_eq!(url.default_display_name(), "https://example.com");

        let system = Target::System {
            tool: SystemTool::TaskManager,
        };
        assert_eq!(system.default_display_name(), "任务管理器");
    }

    #[test]
    fn display_name_priority_is_override_then_scanned_then_default() {
        let mut target = Target::Lnk {
            path: "C:\\dir\\原名.lnk".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        assert_eq!(target.display_name(Some("扫描名")), "扫描名");
        assert_eq!(target.display_name(None), "原名");

        target.display_mut().expect("应有 display").name = Some("自定义名".to_owned());
        assert_eq!(target.display_name(Some("扫描名")), "自定义名");
        assert_eq!(target.display_name(None), "自定义名");
    }

    #[test]
    fn identity_keys_are_case_and_slash_insensitive() {
        let a = Target::Lnk {
            path: "C:\\Program Files\\App\\a.lnk".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        let b = Target::Lnk {
            path: "c:/program files/APP/A.LNK".to_owned(),
            display: Display::default(),
            resolved: None,
        };
        assert_eq!(a.identity_key(), b.identity_key());

        let appx_a = Target::Appx {
            aumid: "Vendor.App_8wekyb3d8bbwe!App".to_owned(),
            display: Display::default(),
        };
        let appx_b = Target::Appx {
            aumid: "vendor.app_8WEKYB3D8BBWE!app".to_owned(),
            display: Display::default(),
        };
        assert_eq!(appx_a.identity_key(), appx_b.identity_key());

        // 不同类别的键不能撞
        let keys: HashSet<String> = [
            a.identity_key(),
            appx_a.identity_key(),
            Target::File {
                path: "C:\\x".to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::Folder {
                path: "C:\\x".to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::Url {
                url: "https://a.com".to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::System {
                tool: SystemTool::Lock,
            }
            .identity_key(),
        ]
        .into_iter()
        .collect();
        assert_eq!(keys.len(), 6);
    }

    /// 固定种子的 xorshift64*（种子非 0），属性测试不引依赖用。
    struct XorShift(u64);

    impl XorShift {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
    }

    #[test]
    fn identity_key_property_ignores_case_slashes_and_padding() {
        let mut rng = XorShift(0x0123_4567_89AB_CDEF);
        let letters = |rng: &mut XorShift, count: u64| -> String {
            (0..count)
                .map(|_| (b'a' + (rng.next() % 26) as u8) as char)
                .collect()
        };
        // 随机路径：盘符 + 2~4 个随机小写段，末段带索引保证不同路径归一后仍不同
        let make_path = |rng: &mut XorShift, index: usize| -> String {
            let mut path = String::from("c:");
            let segment_count = 2 + rng.next() % 3;
            for _ in 0..segment_count {
                path.push('\\');
                let length = 1 + rng.next() % 6;
                path.push_str(&letters(rng, length));
            }
            path.push_str(&format!("\\u{index}"));
            path
        };
        let lnk = |path: &str| Target::Lnk {
            path: path.to_owned(),
            display: Display::default(),
            resolved: None,
        };

        let mut keys = HashSet::new();
        for index in 0..200 {
            let path = make_path(&mut rng, index);
            let canonical = lnk(&path).identity_key();
            // 同一路径的拼写变体：大写、正斜杠、首尾空白、三者组合，键必须相同
            assert_eq!(
                lnk(&path.to_uppercase()).identity_key(),
                canonical,
                "{path}"
            );
            assert_eq!(
                lnk(&path.replace('\\', "/")).identity_key(),
                canonical,
                "{path}"
            );
            assert_eq!(
                lnk(&format!("  {path} ")).identity_key(),
                canonical,
                "{path}"
            );
            let combined = format!("\t{}", path.replace('\\', "/").to_uppercase());
            assert_eq!(lnk(&combined).identity_key(), canonical, "{path}");
            // 不同路径（末段索引不同，归一后不同）的键必须不同
            assert!(
                keys.insert(canonical.clone()),
                "第 {index} 条路径的键与其他路径重复：{canonical}"
            );
        }

        // 同一字符串走六种类型：键两两不同
        let same = "c:\\Tools\\App";
        let six = HashSet::from([
            lnk(same).identity_key(),
            Target::File {
                path: same.to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::Folder {
                path: same.to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::Url {
                url: same.to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::Appx {
                aumid: same.to_owned(),
                display: Display::default(),
            }
            .identity_key(),
            Target::System {
                tool: SystemTool::Lock,
            }
            .identity_key(),
        ]);
        assert_eq!(six.len(), 6, "六种类型的键应两两不同：{six:?}");
    }

    #[test]
    fn id_generator_is_deterministic_and_unique() {
        let mut gen = IdGenerator::with_seed(0x1234);
        let first = gen.next_id("t", |_| false);
        let second = gen.next_id("t", |_| false);
        assert_eq!(first, "t-1235");
        assert_eq!(second, "t-1236");

        // 不同前缀互不影响
        let entry = gen.next_id("e", |_| false);
        assert_eq!(entry, "e-1237");

        // 大量生成不重复
        let mut seen = HashSet::new();
        for _ in 0..1000 {
            let id = gen.next_id("x", |id| seen.contains(id));
            let is_new = seen.insert(id.clone());
            assert!(is_new, "ID 重复：{id}");
        }
    }

    #[test]
    fn id_generator_skips_taken_ids() {
        let mut gen = IdGenerator::with_seed(0);
        let mut taken = HashSet::from(["t-0001".to_owned(), "t-0002".to_owned()]);
        let id = gen.next_id("t", |id| taken.contains(id));
        assert_eq!(id, "t-0003");
        taken.insert(id);
        let next = gen.next_id("t", |id| taken.contains(id));
        assert_eq!(next, "t-0004");
    }

    #[test]
    fn icon_size_steps_are_the_agreed_four() {
        assert_eq!(ICON_SIZE_STEPS, [32, 48, 64, 96]);
        // 默认档在档位表里
        assert!(ICON_SIZE_STEPS.contains(&Settings::default().icon_size));
    }

    #[test]
    fn nearest_icon_size_snaps_to_a_step() {
        for step in ICON_SIZE_STEPS {
            assert_eq!(nearest_icon_size(step as i32), step, "合法档原样返回");
        }
        // 靠哪档归哪档，平手归小档（40 距 32 与 48 相等；80 距 64 与 96 相等）
        assert_eq!(nearest_icon_size(40), 32);
        assert_eq!(nearest_icon_size(60), 64);
        assert_eq!(nearest_icon_size(80), 64, "平手归先出现的较小档");
        assert_eq!(nearest_icon_size(90), 96);
        // 越界贴边，非法回最小档
        assert_eq!(nearest_icon_size(0), 32);
        assert_eq!(nearest_icon_size(-64), 32);
        assert_eq!(nearest_icon_size(10_000), 96);
    }

    /// 按规格独立计算最近档（不调用被测函数）：输入先钳到非负，再取距离最小的档，
    /// 平手归先出现的较小档（严格小于才更新）。
    fn expected_nearest(value: i32) -> u32 {
        let v = value.max(0) as u32;
        let mut best = ICON_SIZE_STEPS[0];
        for &step in &ICON_SIZE_STEPS {
            if step.abs_diff(v) < best.abs_diff(v) {
                best = step;
            }
        }
        best
    }

    #[test]
    fn nearest_icon_size_property_always_lands_on_the_closest_step() {
        // 边界值：档位两侧、零点、i32 两端
        let mut cases: Vec<i32> = vec![
            i32::MIN,
            i32::MIN + 1,
            -256,
            -1,
            0,
            1,
            31,
            32,
            33,
            47,
            48,
            49,
            63,
            64,
            65,
            95,
            96,
            97,
            255,
            256,
            257,
            10_000,
            i32::MAX,
        ];
        // 固定种子的 10000 个随机值：手写 xorshift64*，不引依赖（种子非 0）
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            state
        };
        for _ in 0..10_000 {
            cases.push(next() as u32 as i32);
        }

        for value in cases {
            let got = nearest_icon_size(value);
            assert!(
                ICON_SIZE_STEPS.contains(&got),
                "nearest_icon_size({value}) = {got} 不在档位表里"
            );
            assert_eq!(
                got,
                expected_nearest(value),
                "nearest_icon_size({value}) 不是按规格的最近档"
            );
        }
    }

    #[test]
    fn color_family_defaults_to_blue_when_the_field_is_missing() {
        // 旧 settings.json 没有 color_family 字段：serde 的 default 让它落蓝家族，
        // 而不是整文件解析失败触发 .bak 备份加回默认（storage.rs 的缺字段处理）
        let mut value = serde_json::to_value(Settings::default()).expect("序列化不应失败");
        value
            .as_object_mut()
            .expect("Settings 应当序列化为对象")
            .remove("color_family");
        let settings: Settings = serde_json::from_value(value).expect("缺 color_family 也能解析");
        assert_eq!(settings.color_family, ColorFamily::Blue);
        // snake_case 往返
        assert_eq!(
            serde_json::to_string(&ColorFamily::Purple).unwrap(),
            "\"purple\""
        );
    }

    #[test]
    fn tray_icon_is_shown_by_default_and_when_the_field_is_missing() {
        // 0.1.1 及更早的 settings.json 没有 tray_icon 字段：缺了它按"显示"处理，
        // 老用户升级后托盘图标不会凭空消失，其余设置也不受影响
        let defaults = Settings::default();
        assert!(defaults.tray_icon, "默认显示托盘图标");
        let mut value = serde_json::to_value(&defaults).expect("序列化不应失败");
        value
            .as_object_mut()
            .expect("Settings 应当序列化为对象")
            .remove("tray_icon");
        let settings: Settings = serde_json::from_value(value).expect("缺 tray_icon 也能解析");
        assert!(settings.tray_icon, "缺字段时应当按显示处理");
        assert_eq!(settings, defaults, "缺字段时其余设置不变");
        // 关掉之后能原样存取
        let mut hidden = defaults;
        hidden.tray_icon = false;
        let text = serde_json::to_string(&hidden).expect("序列化不应失败");
        assert!(text.contains("\"tray_icon\":false"), "{text}");
        let loaded: Settings = serde_json::from_str(&text).expect("往返不应失败");
        assert!(!loaded.tray_icon);
    }

    #[test]
    fn theme_tables_cover_every_family_exactly_once() {
        // 直接看表本身：theme_tokens 查不到键会静默回蓝家族，从它取值的测试
        // 探不出"表漏一套"。原创四套在 THEME_TABLE 里各要亮暗两组（用 "家族-亮暗"
        // 字符串做键，ColorFamily 自身没有 Hash），原站八套在 SITE_TABLE 里各只占一项
        let mut seen = HashSet::<String>::new();
        for (key, _) in THEME_TABLE.iter() {
            let label = format!("{:?}-{}", key.0, key.1);
            assert!(seen.insert(label), "键重复：{key:?}");
        }
        for (found, _) in SITE_TABLE.iter() {
            assert!(
                seen.insert(format!("{found:?}-原站")),
                "原站表里重复：{found:?}"
            );
        }
        assert_eq!(
            seen.len(),
            ColorFamily::ALL.len() + 4,
            "两张表合起来：每个家族出现一次，原创四套多一个亮暗变体"
        );
        for family in ColorFamily::ALL {
            let covered = [false, true]
                .iter()
                .any(|dark| seen.contains(&format!("{family:?}-{dark}")))
                || seen.contains(&format!("{family:?}-原站"));
            assert!(covered, "两张表都没有：{family:?}");
        }
    }

    #[test]
    fn theme_table_covers_every_family_in_both_variants() {
        fn is_hex_color(hex: &str) -> bool {
            let body = hex.strip_prefix('#').unwrap_or("");
            (body.len() == 6 || body.len() == 8) && body.chars().all(|c| c.is_ascii_hexdigit())
        }
        for family in ColorFamily::ALL {
            for dark in [false, true] {
                let t = theme_tokens(family, dark);
                for hex in [
                    t.panel_bg,
                    t.window_bg,
                    t.menu_bg,
                    t.button,
                    t.selected_bg,
                    t.tile,
                    t.hover,
                    t.accent,
                    t.primary_bg,
                    t.on_primary,
                    t.text,
                    t.text_dim,
                    t.border,
                    t.danger,
                    t.warning,
                ] {
                    assert!(
                        is_hex_color(hex),
                        "{family:?} dark={dark} 的 {hex} 不是合法 #RRGGBB[AA]"
                    );
                }
            }
        }
    }

    #[test]
    fn blue_family_keeps_the_previous_builtin_colors() {
        // 蓝家族 = 旧版内置色值原样，这是"老用户升级外观零变化"的锚点
        let light = theme_tokens(ColorFamily::Blue, false);
        assert_eq!(light.panel_bg, "#f5f5f7");
        assert_eq!(light.window_bg, "#ffffff");
        assert_eq!(light.accent, "#0066cc");
        assert_eq!(light.primary_bg, "#0066cc");
        assert_eq!(light.on_primary, "#ffffff");
        assert_eq!(light.text, "#1d1d1f");
        assert_eq!(light.text_dim, "#6e6e73");
        let dark = theme_tokens(ColorFamily::Blue, true);
        assert_eq!(dark.panel_bg, "#272729cc", "深色面板底保持 80% 透明铺 Mica");
        assert_eq!(dark.accent, "#2997ff");
        assert_eq!(dark.text_dim, "#a1a1a6");
    }

    #[test]
    fn semantic_colors_follow_the_agreed_strategy() {
        // 语义色按这套配色实际的亮暗取值：主题三值只管得了原创四套
        fn expect(
            family: ColorFamily,
            dark: bool,
            light: &'static str,
            night: &'static str,
        ) -> &'static str {
            if resolves_dark(family, dark) {
                night
            } else {
                light
            }
        }
        // danger 跨家族恒为苹果红（红=危险的不变式）
        for family in ColorFamily::ALL {
            for dark in [false, true] {
                assert_eq!(
                    theme_tokens(family, dark).danger,
                    expect(family, dark, "#d70015", "#ff453a"),
                    "{family:?} dark={dark}"
                );
            }
        }
        // warning 仅强调色是橙/红的家族换苹果黄（避让同相的 accent），其余保持苹果橙
        for (families, light, night) in [
            (
                vec![
                    ColorFamily::Orange,
                    ColorFamily::Autumn,
                    ColorFamily::Cyberpunk,
                    ColorFamily::HackerNews,
                ],
                "#ffcc00",
                "#ffd60a",
            ),
            (
                vec![
                    ColorFamily::Blue,
                    ColorFamily::Purple,
                    ColorFamily::Green,
                    ColorFamily::Sweden,
                    ColorFamily::NavyBlush,
                    ColorFamily::Turquoise,
                    ColorFamily::Sapphire,
                    ColorFamily::Lavender,
                ],
                "#ff9500",
                "#ff9f0a",
            ),
        ] {
            for family in families {
                for dark in [false, true] {
                    assert_eq!(
                        theme_tokens(family, dark).warning,
                        expect(family, dark, light, night),
                        "{family:?} dark={dark}"
                    );
                }
            }
        }
    }

    /// WCAG 相对亮度。
    fn relative_luminance(hex: &str) -> f64 {
        let body = &hex[1..7];
        let channel = |i: usize| {
            let v = u8::from_str_radix(&body[i..i + 2], 16).expect("十六进制") as f64 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (la, lb) = {
            let (x, y) = (relative_luminance(a), relative_luminance(b));
            if x < y {
                (y, x)
            } else {
                (x, y)
            }
        };
        (la + 0.05) / (lb + 0.05)
    }

    #[test]
    fn every_family_is_readable_in_both_variants() {
        // 文字、次要文字、强调色压在窗口底上都要看得清，主按钮上的字也要看得清。
        // 门槛取 3.9：全部家族里最低的是紫丁香亮变体的强调色 #af52de（苹果系统紫，3.96），
        // 它是 2026-12-25 定下并已发布的值，不为了过测试改动它。主文字 7.0。
        // 唯一例外是青碧，见循环里
        for family in ColorFamily::ALL {
            // 青碧是原站的色值：五个色里最深的 #408d86 压在浅青底上也只有 3.38。不为过线
            // 改原站的色；强调色只画开关、按钮底、勾选框与图标这类实心色块，
            // WCAG 对非文字用途的线是 3.0
            let accent_floor = if family == ColorFamily::Turquoise {
                3.3
            } else {
                3.9
            };
            for dark in [false, true] {
                let t = theme_tokens(family, dark);
                let bg = t.window_bg;
                let case = format!("{family:?} dark={dark}");
                assert!(
                    contrast(t.text, bg) >= 7.0,
                    "{case}：主文字对比 {}",
                    contrast(t.text, bg)
                );
                assert!(
                    contrast(t.text_dim, bg) >= 3.9,
                    "{case}：次要文字对比 {}",
                    contrast(t.text_dim, bg)
                );
                assert!(
                    contrast(t.accent, bg) >= accent_floor,
                    "{case}：强调色对比 {}",
                    contrast(t.accent, bg)
                );
                assert!(
                    contrast(t.on_primary, t.primary_bg) >= 3.9,
                    "{case}：主按钮文字对比 {}",
                    contrast(t.on_primary, t.primary_bg)
                );
            }
        }
    }

    /// 参考站（BairesDev AI Colors）给精选八套的五个色值，照原站顺序。它是下面几条测试的
    /// 钉子：表里的色值必须逐字等于这里，防止哪次"调一下"又把原站的色稀释掉
    const SITE_COLORS: [(ColorFamily, [&str; 5]); 8] = [
        (
            ColorFamily::Sweden,
            ["#f5f5f5", "#005b99", "#4e88ca", "#ffd700", "#e9aa2b"],
        ),
        (
            ColorFamily::NavyBlush,
            ["#f2f2f2", "#2c3e50", "#57687c", "#f7cac9", "#926b6a"],
        ),
        (
            ColorFamily::Turquoise,
            ["#e0f2f1", "#26a69a", "#408d86", "#80cbc4", "#43a49b"],
        ),
        (
            ColorFamily::Autumn,
            ["#f7e1b8", "#8b4513", "#61300d", "#ff672a", "#ff7a45"],
        ),
        (
            ColorFamily::Cyberpunk,
            ["#0f0f0f", "#ff6b6b", "#dd4d51", "#00ffff", "#00999b"],
        ),
        (
            ColorFamily::HackerNews,
            ["#1d1f21", "#ff6600", "#ff983f", "#f5f5f5", "#929292"],
        ),
        (
            ColorFamily::Sapphire,
            ["#0f1c2e", "#1f3a5f", "#4d648d", "#3d5a80", "#cee8ff"],
        ),
        (
            ColorFamily::Lavender,
            ["#3b2d4d", "#7b4f8e", "#563763", "#b794c0", "#895896"],
        ),
    ];

    #[test]
    fn site_families_show_the_site_colors_verbatim() {
        // 参考站每套只有一个样子（一个底色加四个色），不分亮暗。底色逐字用原站的第一个色，
        // 强调色逐字用原站五个色之一；主题三值不为它们另造一个变体，亮暗两项是同一组
        for (family, colors) in SITE_COLORS {
            let light = theme_tokens(family, false);
            let dark = theme_tokens(family, true);
            assert_eq!(
                format!("{light:?}"),
                format!("{dark:?}"),
                "{family:?} 的亮暗两组应当是同一组"
            );
            for surface in [light.panel_bg, light.window_bg, light.menu_bg] {
                assert_eq!(
                    surface, colors[0],
                    "{family:?} 的底色应当逐字是原站的第一色"
                );
            }
            assert!(
                colors.contains(&light.accent),
                "{family:?} 的强调色 {} 不在原站五色里",
                light.accent
            );
        }
    }

    #[test]
    fn swatches_of_site_families_carry_the_site_colors() {
        for (family, colors) in SITE_COLORS {
            assert_eq!(source_colors(family), Some(colors), "{family:?}");
        }
        for family in [
            ColorFamily::Blue,
            ColorFamily::Purple,
            ColorFamily::Green,
            ColorFamily::Orange,
        ] {
            assert_eq!(source_colors(family), None, "{family:?} 不是从原站来的");
        }
    }

    #[test]
    fn the_theme_setting_only_switches_the_original_families() {
        for family in [
            ColorFamily::Blue,
            ColorFamily::Purple,
            ColorFamily::Green,
            ColorFamily::Orange,
        ] {
            assert!(!resolves_dark(family, false), "{family:?}");
            assert!(resolves_dark(family, true), "{family:?}");
        }
        // 原站八套固定是本色：北欧蓝、海军粉、青碧、秋赭是亮底，其余四套是暗底
        for family in [
            ColorFamily::Sweden,
            ColorFamily::NavyBlush,
            ColorFamily::Turquoise,
            ColorFamily::Autumn,
        ] {
            assert!(
                !resolves_dark(family, false) && !resolves_dark(family, true),
                "{family:?} 本色是亮底"
            );
        }
        for family in [
            ColorFamily::Cyberpunk,
            ColorFamily::HackerNews,
            ColorFamily::Sapphire,
            ColorFamily::Lavender,
        ] {
            assert!(
                resolves_dark(family, false) && resolves_dark(family, true),
                "{family:?} 本色是暗底"
            );
        }
    }
}

#[cfg(test)]
mod resolved_shortcut_tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn lnk_with(resolved: Option<ResolvedShortcut>) -> Target {
        Target::Lnk {
            path: r"C:\Users\a\Desktop\微信.lnk".to_owned(),
            display: Display::default(),
            resolved,
        }
    }

    fn snapshot() -> ResolvedShortcut {
        ResolvedShortcut {
            path: r"C:\Program Files\WeChat\WeChat.exe".to_owned(),
            args: Some("--profile demo".to_owned()),
            working_dir: Some(r"C:\Program Files\WeChat".to_owned()),
        }
    }

    fn hash_of(target: &Target) -> u64 {
        let mut hasher = DefaultHasher::new();
        target.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn old_layout_json_without_resolved_parses_as_none() {
        let json = r#"{"kind":"lnk","path":"C:\\Users\\a\\Desktop\\微信.lnk","display":{}}"#;
        let target: Target = serde_json::from_str(json).expect("旧格式应当能解析");
        assert_eq!(target, lnk_with(None));
        assert!(matches!(target, Target::Lnk { resolved: None, .. }));
    }

    #[test]
    fn snapshot_round_trips_and_is_skipped_when_absent() {
        let with = lnk_with(Some(snapshot()));
        let value = serde_json::to_value(&with).expect("序列化不应失败");
        assert_eq!(
            value["resolved"]["path"],
            r"C:\Program Files\WeChat\WeChat.exe"
        );
        assert_eq!(value["resolved"]["args"], "--profile demo");
        let back: Target = serde_json::from_value(value.clone()).expect("反序列化不应失败");
        assert_eq!(
            serde_json::to_value(&back).expect("再序列化不应失败"),
            value,
            "快照字段应当往返保真"
        );
        assert!(matches!(
            back,
            Target::Lnk {
                resolved: Some(_),
                ..
            }
        ));

        let without = serde_json::to_value(lnk_with(None)).expect("序列化不应失败");
        assert!(
            without.get("resolved").is_none(),
            "没有快照时不写字段：{without}"
        );
    }

    #[test]
    fn snapshot_missing_optional_fields_defaults_to_none() {
        let json =
            r#"{"kind":"lnk","path":"C:\\a.lnk","display":{},"resolved":{"path":"C:\\a.exe"}}"#;
        let target: Target = serde_json::from_str(json).expect("只有路径的快照应当能解析");
        match target {
            Target::Lnk {
                resolved: Some(saved),
                ..
            } => {
                assert_eq!(saved.path, r"C:\a.exe");
                assert_eq!(saved.args, None);
                assert_eq!(saved.working_dir, None);
            }
            other => panic!("应当是带快照的快捷方式：{other:?}"),
        }
    }

    #[test]
    fn snapshot_does_not_affect_equality_hash_or_identity_key() {
        let bare = lnk_with(None);
        let saved = lnk_with(Some(snapshot()));
        assert_eq!(bare, saved, "快照不参与目标相等判断");
        assert_eq!(hash_of(&bare), hash_of(&saved), "相等目标的哈希必须一致");
        assert_eq!(bare.identity_key(), saved.identity_key());
        let set: HashSet<Target> = [bare.clone(), saved.clone()].into_iter().collect();
        assert_eq!(set.len(), 1, "只有快照不同不能算两个目标");
        let other = lnk_with(Some(ResolvedShortcut {
            path: r"D:\Other\App.exe".to_owned(),
            args: None,
            working_dir: None,
        }));
        assert_eq!(bare, other, "快照内容不同也不影响相等");
    }
}
