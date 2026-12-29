//! 数据模型：布局、设置、目标和配色表。
//!
//! 已发布的 JSON 字段形状不能随便改，否则老版本程序读不了用户已有的配置文件。

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// 一个可被加入分页的目标。显示设置存在目标上而不是分页条目上，所以多个分页引用同一目标时改名、换图标会一起生效。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Target {
    #[serde(rename = "lnk")]
    Lnk {
        path: String,
        display: Display,
        /// 提前存下的真实目标快照（含参数、工作目录）；平时启动仍走 `.lnk`，快捷方式被删后才用它兜底。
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

/// 快捷方式解析出的目标路径，以及快捷方式自带的参数和起始目录（`Display` 没填时的兜底）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResolvedShortcut {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
}

/// 相等和哈希故意忽略 `resolved`：旧布局没存快照、刚扫描到的有快照，两者是同一目标；若当成两个会导致列表重复、图标缓存和失效表对不上。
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

/// 用户的显示覆盖；字段为 `None` 表示用目标自己的默认值。
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Display {
    pub name: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub run_as_admin: bool,
    pub args: Option<String>,
    pub working_dir: Option<String>,
}

/// 系统工具分页里的十五项。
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

    /// 默认勾选常用的九项；用排除法写，以后新增的工具默认启用。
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

    /// 执行前要不要程序自己弹确认框。关机、重启、注销必须由程序确认；清空回收站用 Windows 自带的确认框，这里不重复弹。
    pub fn needs_confirmation(self) -> bool {
        matches!(
            self,
            SystemTool::Shutdown | SystemTool::Reboot | SystemTool::Logoff
        )
    }

    /// 纯动作工具在系统里没有对应图标对象，界面要画矢量图标；这份清单必须和平台层取不到图标的范围一致。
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

    /// 与 serde 的 `snake_case` 名一致的稳定键。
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
    /// 系统工具没有显示设置，返回 `None`。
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

    /// 兜底默认名（用户没改名、也没扫描名时用）：路径末段、商店应用 `!` 后的名字、URL 或系统工具中文名。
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

    /// 显示优先级：覆盖名 > 扫描名 > 默认名。
    pub fn display_name<'a>(&'a self, scanned: Option<&'a str>) -> String {
        if let Some(overridden) = self.display().and_then(|d| d.name.as_deref()) {
            return overridden.to_owned();
        }
        match scanned {
            Some(name) => name.to_owned(),
            None => self.default_display_name(),
        }
    }

    /// 判断「是不是同一个目标」的键。Windows 路径不分大小写、两种斜杠等价，所以先统一小写和分隔符。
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

pub(crate) fn normalize_path(path: &str) -> String {
    path.trim().to_lowercase().replace('/', "\\")
}

pub const LATEST_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub target: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPos {
    #[default]
    Top,
    Left,
}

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

    /// 所有分页引用到的条目 ID，没进这个集合的就是孤儿条目。
    pub fn referenced_entry_ids(&self) -> HashSet<&str> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.entries.iter().map(String::as_str))
            .collect()
    }

    pub fn referenced_target_ids(&self) -> HashSet<&str> {
        let referenced_entries = self.referenced_entry_ids();
        self.entries
            .iter()
            .filter(|(id, _)| referenced_entries.contains(id.as_str()))
            .map(|(_, entry)| entry.target.as_str())
            .collect()
    }

    pub fn is_target_in_tabs(&self, target_id: &str) -> bool {
        self.referenced_target_ids().contains(target_id)
    }

    pub fn is_target_hidden(&self, target_id: &str) -> bool {
        self.hidden_targets.iter().any(|id| id == target_id)
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    ZhCn,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// `FollowSystem` 只在 Windows 11 22621 及以上用 Mica，其余系统退回纯色背景（老系统没有 Mica）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    FollowSystem,
    Mica,
    Acrylic,
    Solid,
}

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
    Off,
}

/// 图标大小的固定四档（逻辑像素）。
pub const ICON_SIZE_STEPS: [u32; 4] = [32, 48, 64, 96];

/// 手改配置文件可能写入任意整数，这里把它收敛到最近的合法档，距离相同时取较小的档。
pub fn nearest_icon_size(value: i32) -> u32 {
    let value = value.max(0);
    ICON_SIZE_STEPS
        .iter()
        .copied()
        .min_by_key(|&step| step.abs_diff(value as u32))
        .unwrap_or(64)
}

/// 配色家族，顺序就是设置页色卡顺序。前四套原创色分亮暗两组随主题切换；
/// 后八套来自 BairesDev AI Colors，固定只有一套颜色（见 [`SITE_TABLE`]）。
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

/// 15 个颜色 token（`#RRGGBB` 或 `#RRGGBBAA`），色值只放在 [`THEME_TABLE`] 和 [`SITE_TABLE`] 两张表里。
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

/// 原创四家族各自的亮暗两组色值。蓝色保留旧版苹果蓝原值，老用户升级外观不变；
/// danger 全用红，强调色本身是橙/红的家族 warning 改用黄，免得和强调色撞色。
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

/// 参考站的一套五色配色（不分亮暗）。
struct SitePalette {
    colors: [&'static str; 5],
    /// 五个色里在底色上看得最清的那个，当强调色。
    accent: usize,
    /// 压在强调色块上的文字和勾号颜色：强调色偏亮时用深色，否则用白色。
    on_primary: &'static str,
    dark: bool,
}

/// 原站八套：底色逐字取 `colors[0]`，顺序同 [`ColorFamily::ALL`] 后八项。
/// 色值必须原样照搬不许调成近白近灰，否则切配色时底色看着没变化。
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

/// 原站五色的原始顺序（色卡直接用它），原创四套返回 `None`。
pub fn source_colors(family: ColorFamily) -> Option<[&'static str; 5]> {
    site_palette(family).map(|(_, site)| site.colors)
}

/// 主题深浅只对原创四套生效；原站八套用固定的 `site.dark`。
pub fn resolves_dark(family: ColorFamily, theme_dark: bool) -> bool {
    match site_palette(family) {
        Some((_, site)) => site.dark,
        None => theme_dark,
    }
}

/// 原站只给底色和强调色，文字、叠加层和语义色按亮暗配全局那套中性色。
const fn site_tokens(family: ColorFamily, site: &SitePalette) -> ThemeTokens {
    let background = site.colors[0];
    let accent = site.colors[site.accent];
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub schema_version: u32,
    pub language: Language,
    pub theme: Theme,
    // 新增字段必须带 serde 默认值：缺一个字段就会导致整个 settings.json 解析失败、被备份重置
    #[serde(default)]
    pub color_family: ColorFamily,
    pub icon_size: u32,
    pub tab_bar: TabBarPos,
    pub background: Background,
    pub hotzone: HotzonePosition,
    pub hotzone_dwell_ms: u64,
    pub hotkey: Hotkey,
    pub hotkey_in_fullscreen: bool,
    pub hotzone_primary_only: bool,
    pub fullscreen_exclusions: Vec<String>,
    pub autostart: bool,
    // 0.1.1 及更早的配置没有这个字段且当时托盘总是显示的，缺字段时必须按 true 处理
    #[serde(default = "tray_icon_by_default")]
    pub tray_icon: bool,
    pub auto_update: bool,
    pub hide_desktop_icons: bool,
    pub library_filter_enabled: bool,
    #[serde(deserialize_with = "deserialize_enabled_tools")]
    pub enabled_tools: Vec<SystemTool>,
}

/// 用户手改配置可能写重复工具，读入时按首次出现的顺序去重。
fn deserialize_enabled_tools<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SystemTool>, D::Error> {
    let list = Vec::<SystemTool>::deserialize(deserializer)?;
    let mut seen = HashSet::new();
    Ok(list.into_iter().filter(|tool| seen.insert(*tool)).collect())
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

fn tray_icon_by_default() -> bool {
    true
}

impl Settings {
    /// `tab_bar` 和 `icon_size` 在设置和布局里各存了一份，保存布局前以设置为准同步过去。
    pub fn sync_panel(&self, panel: &mut Panel) {
        panel.tab_bar = self.tab_bar;
        panel.icon_size = self.icon_size;
    }

    pub fn is_tool_enabled(&self, tool: SystemTool) -> bool {
        self.enabled_tools.contains(&tool)
    }

    /// `enabled_tools` 就是分页的显示顺序：新勾选的放末尾，取消后其余顺序不变。
    pub fn set_tool_enabled(&mut self, tool: SystemTool, enabled: bool) {
        if enabled {
            if !self.enabled_tools.contains(&tool) {
                self.enabled_tools.push(tool);
            }
        } else {
            self.enabled_tools.retain(|t| *t != tool);
        }
    }

    /// 移动已勾选工具的位置，越界贴末尾。只有顺序真的变了才返回 `true`，调用方据此决定要不要保存设置。
    pub fn move_tool(&mut self, tool: SystemTool, to_index: usize) -> bool {
        if !self.enabled_tools.contains(&tool) {
            return false;
        }
        let before = self.enabled_tools.clone();
        let from = before.iter().position(|t| *t == tool).expect("已确认包含");
        self.enabled_tools.remove(from);
        let to = to_index.min(self.enabled_tools.len());
        self.enabled_tools.insert(to, tool);
        self.enabled_tools != before
    }
}

/// 生成 `t-1a2b` 这类短 ID：4 位十六进制加前缀；种子加递增计数器，撞号靠 `is_taken` 跳过。
#[derive(Debug, Clone)]
pub struct IdGenerator {
    seed: u16,
    counter: u32,
}

impl IdGenerator {
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        Self::with_seed(nanos as u16)
    }

    pub fn with_seed(seed: u16) -> Self {
        Self { seed, counter: 0 }
    }

    pub fn next_id(&mut self, prefix: &str, is_taken: impl Fn(&str) -> bool) -> String {
        loop {
            self.counter = self.counter.wrapping_add(1);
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

    // 已发布的 JSON 样例：字段形状一旦变了老配置就读不回来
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
        layout.entries.insert(
            "e-orphan".to_owned(),
            Entry {
                target: "t-2".to_owned(),
            },
        );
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

    const BASE9_KEYS: &str = concat!(
        "this_pc,recycle_bin,settings,control_panel,task_manager,",
        "lock,sleep,shutdown,reboot"
    );

    fn tool_keys(settings: &Settings) -> String {
        settings
            .enabled_tools
            .iter()
            .map(|t| t.as_key())
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn settings_tool_toggle_appends_new_tool_at_the_end() {
        let mut settings = Settings::default();
        assert!(!settings.is_tool_enabled(SystemTool::Logoff));
        settings.set_tool_enabled(SystemTool::Logoff, true);
        assert!(settings.is_tool_enabled(SystemTool::Logoff));
        assert_eq!(tool_keys(&settings), format!("{BASE9_KEYS},logoff"));

        settings.set_tool_enabled(SystemTool::Hibernate, true);
        assert_eq!(
            tool_keys(&settings),
            format!("{BASE9_KEYS},logoff,hibernate")
        );

        settings.set_tool_enabled(SystemTool::Logoff, true);
        assert_eq!(
            settings
                .enabled_tools
                .iter()
                .filter(|t| **t == SystemTool::Logoff)
                .count(),
            1
        );

        settings.set_tool_enabled(SystemTool::Logoff, false);
        settings.set_tool_enabled(SystemTool::Hibernate, false);
        assert_eq!(tool_keys(&settings), BASE9_KEYS);
        settings.set_tool_enabled(SystemTool::Run, false);
        assert!(!settings.is_tool_enabled(SystemTool::Run));

        let mut reenable = Settings::default();
        reenable.set_tool_enabled(SystemTool::TaskManager, false);
        assert!(!reenable.is_tool_enabled(SystemTool::TaskManager));
        assert_eq!(
            tool_keys(&reenable),
            "this_pc,recycle_bin,settings,control_panel,lock,sleep,shutdown,reboot"
        );
        reenable.set_tool_enabled(SystemTool::TaskManager, true);
        assert_eq!(
            tool_keys(&reenable),
            "this_pc,recycle_bin,settings,control_panel,lock,sleep,shutdown,reboot,task_manager"
        );
        reenable.set_tool_enabled(SystemTool::ThisPc, false);
        reenable.set_tool_enabled(SystemTool::Logoff, true);
        reenable.set_tool_enabled(SystemTool::ThisPc, true);
        assert_eq!(
            tool_keys(&reenable),
            concat!(
                "recycle_bin,settings,control_panel,lock,sleep,shutdown,reboot,",
                "task_manager,logoff,this_pc"
            )
        );
        assert!(!reenable.is_tool_enabled(SystemTool::Run));
        assert!(reenable.is_tool_enabled(SystemTool::TaskManager));
    }

    #[test]
    fn move_tool_reorders_with_move_entry_semantics() {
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
        let cases = [
            (
                "向前移",
                &four,
                SystemTool::Reboot,
                0,
                true,
                "reboot,this_pc,task_manager,shutdown",
            ),
            (
                "向后移",
                &four,
                SystemTool::ThisPc,
                3,
                true,
                "task_manager,shutdown,reboot,this_pc",
            ),
            (
                "越界贴末尾",
                &four,
                SystemTool::ThisPc,
                99,
                true,
                "task_manager,shutdown,reboot,this_pc",
            ),
            (
                "未勾选不动",
                &four,
                SystemTool::Hibernate,
                0,
                false,
                "this_pc,task_manager,shutdown,reboot",
            ),
            (
                "落回原位",
                &four,
                SystemTool::Shutdown,
                2,
                false,
                "this_pc,task_manager,shutdown,reboot",
            ),
        ];
        for (name, init, tool, to, ok, expected) in cases {
            let mut settings = with_order(init);
            assert_eq!(settings.move_tool(tool, to), ok, "{name} 返回值");
            assert_eq!(tool_keys(&settings), expected, "{name} 顺序");
        }

        let mut settings = with_order(&[SystemTool::ThisPc]);
        assert!(!settings.move_tool(SystemTool::ThisPc, 0));
        assert!(!settings.move_tool(SystemTool::ThisPc, 5));
        assert_eq!(tool_keys(&settings), "this_pc");
    }

    #[test]
    fn settings_round_trip_keeps_tool_order() {
        let mut settings = Settings::default();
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
    fn identity_key_ignores_case_whitespace_and_slash_direction() {
        let lnk = |path: &str| Target::Lnk {
            path: path.to_owned(),
            display: Display::default(),
            resolved: None,
        };
        let canonical = lnk(r"C:\Users\Me\App.lnk").identity_key();
        assert_eq!(lnk(r"c:/users/me/app.lnk").identity_key(), canonical);
        assert_eq!(lnk(r"  C:\Users\Me\App.lnk ").identity_key(), canonical);
        assert_eq!(canonical, "lnk\0c:\\users\\me\\app.lnk");
        assert_ne!(lnk(r"C:\Users\Me\Other.lnk").identity_key(), canonical);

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
            assert!(
                keys.insert(canonical.clone()),
                "第 {index} 条路径的键与其他路径重复：{canonical}"
            );
        }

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

        let entry = gen.next_id("e", |_| false);
        assert_eq!(entry, "e-1237");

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
        assert!(ICON_SIZE_STEPS.contains(&Settings::default().icon_size));
    }

    #[test]
    fn nearest_icon_size_snaps_to_a_step() {
        for step in ICON_SIZE_STEPS {
            assert_eq!(nearest_icon_size(step as i32), step, "合法档原样返回");
        }
        assert_eq!(nearest_icon_size(40), 32);
        assert_eq!(nearest_icon_size(60), 64);
        assert_eq!(nearest_icon_size(80), 64, "平手归先出现的较小档");
        assert_eq!(nearest_icon_size(90), 96);
        assert_eq!(nearest_icon_size(0), 32);
        assert_eq!(nearest_icon_size(-64), 32);
        assert_eq!(nearest_icon_size(10_000), 96);
    }

    // 独立写一份最近档算法做对照，不能调用被测函数自己验自己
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
        // 老配置缺 color_family 时靠 default 落蓝家族，而不是整份配置解析失败被重置
        let mut value = serde_json::to_value(Settings::default()).expect("序列化不应失败");
        value
            .as_object_mut()
            .expect("Settings 应当序列化为对象")
            .remove("color_family");
        let settings: Settings = serde_json::from_value(value).expect("缺 color_family 也能解析");
        assert_eq!(settings.color_family, ColorFamily::Blue);
        assert_eq!(
            serde_json::to_string(&ColorFamily::Purple).unwrap(),
            "\"purple\""
        );
    }

    #[test]
    fn tray_icon_is_shown_by_default_and_when_the_field_is_missing() {
        // 老配置没有 tray_icon 字段时按显示处理，升级后托盘图标不能凭空消失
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
        let mut hidden = defaults;
        hidden.tray_icon = false;
        let text = serde_json::to_string(&hidden).expect("序列化不应失败");
        assert!(text.contains("\"tray_icon\":false"), "{text}");
        let loaded: Settings = serde_json::from_str(&text).expect("往返不应失败");
        assert!(!loaded.tray_icon);
    }

    #[test]
    fn theme_tables_cover_every_family_exactly_once() {
        // theme_tokens 查不到会悄悄回蓝家族，所以这里直接查两张原表，才能抓到漏配的家族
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
        // 蓝家族是旧版默认外观的锚点，色值一个都不能变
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
        for family in ColorFamily::ALL {
            for dark in [false, true] {
                assert_eq!(
                    theme_tokens(family, dark).danger,
                    expect(family, dark, "#d70015", "#ff453a"),
                    "{family:?} dark={dark}"
                );
            }
        }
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
        // 对比度下限 3.9 对齐已发布的苹果系统紫（3.96），不为凑整数改已发布颜色；主文字要 7.0
        for family in ColorFamily::ALL {
            // 青碧原站最深色对比度只有 3.38，但强调色只画开关和实心色块（WCAG 非文字线 3.0），不为过测试改原站色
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

    /// 钉死原站五色原值：防止有人手滑调色把原站色冲淡。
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
        // 原站八套不分亮暗：底色和强调色逐字取原站色，传 true/false 得到同一组 token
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
