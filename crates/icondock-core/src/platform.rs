//! 平台能力契约：核心逻辑和界面层只通过 [`Platform`] 调系统功能，不直接碰 Windows API。
//!
//! 方法都是同步的，扫描、取图标、启动这类慢操作要由调用方放到后台线程。
//! 改系统状态的操作（启动、关机、隐藏桌面图标等）在这里直接执行，确认弹窗由界面层负责。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub use crate::model::{SystemTool, Target};

pub type PlatformResult<T> = Result<T, PlatformError>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    #[error("不支持的操作：{0}")]
    Unsupported(String),
    #[error("{0}")]
    System(String),
    #[error("找不到：{0}")]
    NotFound(String),
}

/// 扫描出来的一条原始结果，未过滤卸载、帮助、许可证之类条目（过滤在 `library` 做）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTarget {
    pub target: Target,
    pub name: String,
    pub source: LibrarySource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibrarySource {
    UserStartMenu,
    CommonStartMenu,
    /// 桌面只收顶层的快捷方式，文件夹里的不算桌面图标。
    Desktop,
    AppsFolder,
}

/// RGBA8 像素，每像素 4 字节，未预乘透明度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaIcon {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        debug_assert_eq!(pixels.len(), (width as usize) * (height as usize) * 4);
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// 一次启动请求。参数、工作目录与提权只对快捷方式和文件有效，其余类型提权会报不支持。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub target: Target,
    pub run_as_admin: bool,
    pub args: Option<String>,
    pub working_dir: Option<PathBuf>,
}

/// 快捷方式的解析结果：目标路径（环境变量已展开）以及快捷方式自带的参数、工作目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutInfo {
    pub target: PathBuf,
    pub args: Option<String>,
    pub working_dir: Option<PathBuf>,
}

impl ShortcutInfo {
    pub fn into_resolved(self) -> crate::model::ResolvedShortcut {
        crate::model::ResolvedShortcut {
            path: self.target.to_string_lossy().into_owned(),
            args: self.args.filter(|a| !a.is_empty()),
            working_dir: self
                .working_dir
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.to_string_lossy().into_owned()),
        }
    }
}

/// 屏幕上的矩形，物理像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 屏幕上的点，物理像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// 一块显示器。坐标以主屏左上角为原点，左侧或上方的副屏坐标可以是负数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    /// 整块屏幕范围，包含任务栏遮挡的部分。
    pub bounds: Rect,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    /// `%APPDATA%\IconDock`：放配置文件。
    pub config: PathBuf,
    /// `%LOCALAPPDATA%\IconDock`：放图标缓存和下载中的更新。
    pub local: PathBuf,
    pub logs: PathBuf,
}

pub trait Platform: Send + Sync {
    // ---- 应用库 ----

    /// 扫描开始菜单两级目录、桌面顶层快捷方式和 `shell:AppsFolder`；同一程序的桌面快捷方式让位给开始菜单那份。
    fn scan_library(&self) -> PlatformResult<Vec<ScannedTarget>>;

    /// 快捷方式目标为空（如 MSI 广告快捷方式）返回 `Ok(None)`，不判失效；快捷方式文件本身不在返回 `NotFound`。
    /// 路径里的环境变量必须展开成真实目录再返回，否则系统自带程序会被误判成失效。
    fn shortcut_target(&self, path: &Path) -> PlatformResult<Option<PathBuf>>;

    /// 默认只取目标路径，参数与工作目录留空，由真实平台实现补齐。
    fn shortcut_info(&self, path: &Path) -> PlatformResult<Option<ShortcutInfo>> {
        self.shortcut_target(path).map(|target| {
            target.map(|target| ShortcutInfo {
                target,
                args: None,
                working_dir: None,
            })
        })
    }

    /// 每次调用都重新取图标，`size` 是物理像素边长；缓存由调用方管。
    fn icon(&self, target: &Target, size: u32) -> PlatformResult<Option<RgbaIcon>>;

    // ---- 启动 ----

    /// 启动目标，返回的错误说明可以直接给用户看。
    fn launch(&self, request: &LaunchRequest) -> PlatformResult<()>;

    /// 直接执行系统工具（包括睡眠、关机、重启），本层不弹确认，确认必须由界面层先做。
    fn run_system_tool(&self, tool: SystemTool) -> PlatformResult<()>;

    fn hibernate_available(&self) -> bool;

    // ---- 对话框 ----

    /// 系统打开文件对话框，取消返回 `Ok(None)`；`filter` 格式如 `说明|*.exe;*.lnk|说明|*.*`（末尾不带竖线）。
    /// 模态对话框必须在界面线程调用，期间面板不能因失焦自动收起，否则对话框会被一起藏掉。
    fn pick_file(&self, filter: &str) -> PlatformResult<Option<PathBuf>>;

    /// 同 [`Platform::pick_file`]，选文件夹用。
    fn pick_folder(&self) -> PlatformResult<Option<PathBuf>>;

    // ---- 屏幕与前台 ----

    /// 前台是否全屏（查询失败按否处理）。这里不看用户排除列表，排除规则由界面层再查进程名过滤。
    fn foreground_is_fullscreen(&self) -> bool;

    /// 前台进程的可执行文件名（不含路径），取不到返回 `None`。
    fn foreground_process_name(&self) -> Option<String>;

    /// 前台窗口是否属于本进程。面板弹出右键菜单或文件对话框时靠它区分「点别处」和「开自家弹窗」。
    fn foreground_is_ours(&self) -> bool;

    /// 至少一块显示器，且恰好一块主屏。
    fn monitors(&self) -> PlatformResult<Vec<Monitor>>;

    fn cursor_position(&self) -> Option<Point>;

    // ---- 系统设置 ----

    fn desktop_icons_hidden(&self) -> PlatformResult<bool>;

    fn set_desktop_icons_hidden(&self, hidden: bool) -> PlatformResult<()>;

    fn autostart_enabled(&self) -> PlatformResult<bool>;

    fn set_autostart_enabled(&self, enabled: bool) -> PlatformResult<()>;

    fn os_build_number(&self) -> u32;

    /// BCP-47 语言标签，如 `zh-CN`。
    fn system_language(&self) -> String;

    /// 系统读不到深浅色设置时按浅色返回，跟 Windows 新装默认一致。
    fn system_prefers_light(&self) -> bool;

    // ---- 路径与排序 ----

    /// 只返回路径，不负责创建目录。
    fn data_dirs(&self) -> PlatformResult<DataDirs>;

    /// 中文拼音序、不区分大小写；必须是稳定全序，否则排序结果会乱。
    fn compare_names(&self, a: &str, b: &str) -> Ordering;
}

/// 用只读方法检查一个平台实现是否满足契约，返回违反项列表（空表示通过）。
pub fn contract_violations(platform: &dyn Platform) -> Vec<String> {
    let mut problems = Vec::new();

    let monitors = match platform.monitors() {
        Ok(monitors) => monitors,
        Err(error) => {
            problems.push(format!("monitors 返回错误：{error}"));
            Vec::new()
        }
    };
    problems.extend(monitor_violations(&monitors));

    if platform.os_build_number() == 0 {
        problems.push("os_build_number 不该是 0".to_owned());
    }
    if platform.system_language().is_empty() {
        problems.push("system_language 不该是空的".to_owned());
    }

    if let Ok(dirs) = platform.data_dirs() {
        problems.extend(data_dir_violations(&dirs));
    }

    problems.extend(name_comparator_violations(|a, b| {
        platform.compare_names(a, b)
    }));

    // 这几个只要求不崩溃
    let _ = platform.foreground_is_fullscreen();
    let _ = platform.foreground_process_name();
    let _ = platform.foreground_is_ours();
    let _ = platform.cursor_position();

    problems
}

fn monitor_violations(monitors: &[Monitor]) -> Vec<String> {
    let mut problems = Vec::new();
    if monitors.is_empty() {
        problems.push("monitors 是空的，至少要有一块显示器".to_owned());
    }
    if monitors.iter().filter(|monitor| monitor.is_primary).count() != 1 {
        problems.push("monitors 里恰好要有一块主屏".to_owned());
    }
    for monitor in monitors {
        if monitor.bounds.width <= 0 || monitor.bounds.height <= 0 {
            problems.push(format!("显示器 {monitor:?} 的宽高要为正"));
        }
        if monitor.scale_factor.is_nan() || monitor.scale_factor <= 0.0 {
            problems.push(format!("显示器 {monitor:?} 的缩放系数要为正"));
        }
    }
    problems
}

fn data_dir_violations(dirs: &DataDirs) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, dir) in [
        ("config", &dirs.config),
        ("local", &dirs.local),
        ("logs", &dirs.logs),
    ] {
        if dir.as_os_str().is_empty() {
            problems.push(format!("data_dirs 的 {name} 目录不该是空的"));
        }
    }
    if dirs.config == dirs.local || dirs.local == dirs.logs || dirs.config == dirs.logs {
        problems.push("data_dirs 的三个目录不该相同".to_owned());
    }
    problems
}

fn name_comparator_violations(compare: impl Fn(&str, &str) -> Ordering) -> Vec<String> {
    let mut problems = Vec::new();
    const NAMES: [&str; 6] = ["", "a", "A", "微信", "Visual Studio Code", "7-Zip"];
    for a in NAMES {
        for b in NAMES {
            let forward = compare(a, b);
            let backward = compare(b, a);
            if forward != backward.reverse() {
                problems.push(format!("compare_names({a:?}, {b:?}) 不是反对称的"));
            }
            if a == b && forward != Ordering::Equal {
                problems.push(format!("compare_names({a:?}, {a:?}) 应当相等"));
            }
            if !a.is_empty() && a.to_lowercase() == b.to_lowercase() && forward != Ordering::Equal {
                problems.push(format!("compare_names({a:?}, {b:?}) 应当不区分大小写"));
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(width: i32, height: i32, scale_factor: f64, is_primary: bool) -> Monitor {
        Monitor {
            bounds: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            scale_factor,
            is_primary,
        }
    }

    fn dirs(config: &str, local: &str, logs: &str) -> DataDirs {
        DataDirs {
            config: PathBuf::from(config),
            local: PathBuf::from(local),
            logs: PathBuf::from(logs),
        }
    }

    #[test]
    fn monitor_rules_are_silent_for_a_normal_display() {
        assert!(monitor_violations(&[monitor(1920, 1080, 1.0, true)]).is_empty());
        let two = [
            monitor(2560, 1440, 1.0, true),
            monitor(1920, 1080, 1.5, false),
        ];
        assert!(monitor_violations(&two).is_empty());
    }

    #[test]
    fn monitor_rules_catch_a_zero_width_and_a_zero_height_separately() {
        for (w, h) in [(0, 1080), (1920, 0)] {
            let problems = monitor_violations(&[monitor(w, h, 1.0, true)]);
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains("宽高要为正"));
        }
    }

    #[test]
    fn monitor_rules_catch_nan_and_non_positive_scale_separately() {
        for scale in [f64::NAN, 0.0, -1.0] {
            let problems = monitor_violations(&[monitor(1920, 1080, scale, true)]);
            assert_eq!(problems.len(), 1, "缩放 {scale}：{problems:?}");
            assert!(problems[0].contains("缩放系数要为正"), "{problems:?}");
        }
    }

    #[test]
    fn monitor_rules_catch_no_display_and_a_wrong_primary_count() {
        assert_eq!(
            monitor_violations(&[]),
            [
                "monitors 是空的，至少要有一块显示器",
                "monitors 里恰好要有一块主屏"
            ]
        );
        assert_eq!(
            monitor_violations(&[monitor(1920, 1080, 1.0, false)]),
            ["monitors 里恰好要有一块主屏"]
        );
        assert_eq!(
            monitor_violations(&[
                monitor(1920, 1080, 1.0, true),
                monitor(1920, 1080, 1.0, true)
            ]),
            ["monitors 里恰好要有一块主屏"]
        );
    }

    #[test]
    fn data_dir_rules_are_silent_for_three_distinct_directories() {
        assert!(data_dir_violations(&dirs("C:\\a", "C:\\b", "C:\\c")).is_empty());
    }

    #[test]
    fn data_dir_rules_catch_each_equal_pair() {
        for (a, b, c) in [
            ("C:\\a", "C:\\a", "C:\\c"),
            ("C:\\a", "C:\\b", "C:\\b"),
            ("C:\\a", "C:\\b", "C:\\a"),
        ] {
            assert_eq!(
                data_dir_violations(&dirs(a, b, c)),
                ["data_dirs 的三个目录不该相同"]
            );
        }
    }

    #[test]
    fn data_dir_rules_name_the_empty_directory() {
        for (a, b, c, msg) in [
            ("", "C:\\b", "C:\\c", "data_dirs 的 config 目录不该是空的"),
            ("C:\\a", "C:\\b", "", "data_dirs 的 logs 目录不该是空的"),
        ] {
            assert_eq!(data_dir_violations(&dirs(a, b, c)), [msg]);
        }
    }

    #[test]
    fn name_rules_accept_a_case_insensitive_total_order() {
        let compare = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
        assert!(name_comparator_violations(compare).is_empty());
    }

    #[test]
    fn name_rules_catch_a_case_sensitive_comparator() {
        let problems = name_comparator_violations(|a, b| a.cmp(b));
        assert_eq!(
            problems,
            [
                "compare_names(\"a\", \"A\") 应当不区分大小写",
                "compare_names(\"A\", \"a\") 应当不区分大小写",
            ]
        );
    }

    #[test]
    fn name_rules_catch_a_comparator_that_is_not_a_total_order() {
        let problems = name_comparator_violations(|_, _| Ordering::Less);
        assert!(
            problems.iter().any(|p| p.contains("不是反对称")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("应当相等")),
            "{problems:?}"
        );
    }
}
