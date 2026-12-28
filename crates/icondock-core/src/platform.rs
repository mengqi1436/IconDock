//! 平台能力契约。
//!
//! 核心逻辑和界面层只通过 [`Platform`] 使用系统功能，不直接调用 Windows API。
//! 真实实现在 `icondock-platform`，内存假实现在 [`crate::fake`]。
//!
//! 方法都是同步的。会花时间的方法（扫描、取图标、启动）由调用方放到后台线程。
//! 会改变系统状态的方法（启动、隐藏桌面图标、开机自启）不在这里做任何确认，
//! 确认对话框是界面层的事。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

// 重导出：用契约的代码从这一处导入就够了
pub use crate::model::{SystemTool, Target};

pub type PlatformResult<T> = Result<T, PlatformError>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    /// 这个目标或这台机器不支持该操作，例如给商店应用提权、机器上没有开启休眠。
    #[error("不支持的操作：{0}")]
    Unsupported(String),
    /// 系统调用失败。`0` 是可以直接显示给用户的说明。
    #[error("{0}")]
    System(String),
    /// 要找的东西不存在。
    #[error("找不到：{0}")]
    NotFound(String),
}

/// 扫描应用库得到的一条。
///
/// 扫描不做任何过滤。"卸载、帮助、许可证"这类条目的过滤由 M1 的 `library` 模块负责，
/// 那里可以用内存数据做单元测试。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTarget {
    pub target: Target,
    /// 显示名称。快捷方式是去掉扩展名的文件名，商店应用取自清单。
    pub name: String,
    pub source: LibrarySource,
}

/// 应用库条目的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibrarySource {
    /// 当前用户的开始菜单
    UserStartMenu,
    /// 所有用户共用的开始菜单
    CommonStartMenu,
    /// 用户桌面与公共桌面顶层的快捷方式（不递归：桌面文件夹里的东西不是桌面图标）
    Desktop,
    /// `shell:AppsFolder` 里的打包应用
    AppsFolder,
}

/// 一个图标，RGBA8，每像素 4 字节，不预乘。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaIcon {
    /// `pixels` 的长度必须是宽乘高乘 4。
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        debug_assert_eq!(pixels.len(), (width as usize) * (height as usize) * 4);
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// 一次启动请求。参数、工作目录与提权只对快捷方式与文件两类有效。
/// 给其余类型请求提权会返回 [`PlatformError::Unsupported`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub target: Target,
    /// 只对这一次启动提权，只有快捷方式与文件支持。其余类型会返回
    /// [`PlatformError::Unsupported`]。
    pub run_as_admin: bool,
    pub args: Option<String>,
    pub working_dir: Option<PathBuf>,
}

/// 快捷方式的完整解析结果：目标绝对路径（环境变量已展开）与它自带的参数、工作目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutInfo {
    pub target: PathBuf,
    pub args: Option<String>,
    pub working_dir: Option<PathBuf>,
}

impl ShortcutInfo {
    /// 转成布局里保存的 [`crate::model::ResolvedShortcut`] 快照。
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

/// 屏幕上的一个矩形，物理像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 屏幕上的一个点，物理像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// 一块显示器。坐标可以是负数，原点在主屏左上角。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    /// 整块屏幕，含任务栏
    pub bounds: Rect,
    /// 1.0、1.25、1.5、2.0 这样的缩放系数
    pub scale_factor: f64,
    pub is_primary: bool,
}

/// 程序使用的三个数据目录，见方案 6.1。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    /// `%APPDATA%\IconDock`：`settings.json` 与 `layout.json`
    pub config: PathBuf,
    /// `%LOCALAPPDATA%\IconDock`：图标缓存与下载中的更新
    pub local: PathBuf,
    /// `%LOCALAPPDATA%\IconDock\logs`：日志与 minidump
    pub logs: PathBuf,
}

/// 系统功能的契约。三个 crate 并行开发时以这里的签名为准。
pub trait Platform: Send + Sync {
    // ---- 应用库 ----

    /// 扫描开始菜单的用户级与系统级目录、用户桌面与公共桌面顶层的快捷方式，
    /// 再加 `shell:AppsFolder`。桌面快捷方式与开始菜单快捷方式指向同一程序时只留
    /// 开始菜单那份。耗时有几百毫秒，调用方放到后台线程。
    fn scan_library(&self) -> PlatformResult<Vec<ScannedTarget>>;

    /// 解析快捷方式的目标路径，目标里的环境变量按当前进程的环境展开。
    ///
    /// 返回 `Ok(None)` 表示这个快捷方式的目标为空，例如 MSI 广告快捷方式，它们不判失效。
    /// 快捷方式文件本身不存在时返回 [`PlatformError::NotFound`]。
    fn shortcut_target(&self, path: &Path) -> PlatformResult<Option<PathBuf>>;

    /// 解析快捷方式的完整启动信息（目标绝对路径、自带参数、工作目录）。
    /// 默认实现只取目标路径，参数与工作目录为空；真实平台实现会补齐。
    fn shortcut_info(&self, path: &Path) -> PlatformResult<Option<ShortcutInfo>> {
        self.shortcut_target(path).map(|target| {
            target.map(|target| ShortcutInfo {
                target,
                args: None,
                working_dir: None,
            })
        })
    }

    /// 取目标的图标，边长 `size` 是物理像素。取不到时返回 `Ok(None)`，由调用方用默认图标。
    /// 每次调用都重新提取，缓存是调用方的事。
    fn icon(&self, target: &Target, size: u32) -> PlatformResult<Option<RgbaIcon>>;

    // ---- 启动 ----

    /// 启动一个目标。失败时返回的错误的说明可以直接显示给用户。
    fn launch(&self, request: &LaunchRequest) -> PlatformResult<()>;

    /// 执行一项系统工具。睡眠、关机、重启这类动作由这里直接执行，不弹确认。
    fn run_system_tool(&self, tool: SystemTool) -> PlatformResult<()>;

    /// 这台机器能不能休眠。不能时"休眠"这一项置灰。
    fn hibernate_available(&self) -> bool;

    // ---- 对话框 ----

    /// 弹出系统的"打开文件"对话框，返回用户选中的文件；用户取消时返回 `Ok(None)`。
    ///
    /// `filter` 是文件类型过滤器，写成 `说明|*.exe;*.lnk|说明|*.*`，说明与模式成对出现，
    /// 末尾不带竖线。对话框是模态的，必须在界面线程上调用；调用期间调用方要保证面板
    /// 不因失去前台而隐藏（方案 4.7 的"自有弹出物"）。
    fn pick_file(&self, filter: &str) -> PlatformResult<Option<PathBuf>>;

    /// 弹出系统的"选择文件夹"对话框，返回用户选中的文件夹；用户取消时返回 `Ok(None)`。
    /// 调用要求同 [`Platform::pick_file`]。
    fn pick_folder(&self) -> PlatformResult<Option<PathBuf>>;

    // ---- 屏幕与前台 ----

    /// 前台窗口是不是全屏程序。规则见方案 7.4 的前两步。查询失败按"不是全屏"处理。
    ///
    /// 这里不看用户的排除列表。界面层要再用 [`Platform::foreground_process_name`] 对照列表，
    /// 在列表里的进程即使是全屏也不暂停热区与热键。
    fn foreground_is_fullscreen(&self) -> bool;

    /// 前台窗口所属进程的可执行文件名，不含路径，例如 `explorer.exe`。取不到时返回 `None`。
    fn foreground_process_name(&self) -> Option<String>;

    /// 当前前台窗口是不是本进程的。面板因自己的右键菜单、文件对话框、添加窗口失去前台时
    /// 用它判断这次失焦不算"点到了别处"（方案 7.2）。查询失败按"不是"处理。
    fn foreground_is_ours(&self) -> bool;

    /// 当前的显示器列表。至少有一块，其中恰好有一块是主屏。
    fn monitors(&self) -> PlatformResult<Vec<Monitor>>;

    /// 鼠标位置，物理像素。
    fn cursor_position(&self) -> Option<Point>;

    // ---- 系统设置 ----

    /// 桌面图标现在是不是隐藏的，与是不是本程序隐藏的无关。
    fn desktop_icons_hidden(&self) -> PlatformResult<bool>;

    /// 隐藏或显示桌面图标。
    fn set_desktop_icons_hidden(&self, hidden: bool) -> PlatformResult<()>;

    fn autostart_enabled(&self) -> PlatformResult<bool>;

    /// 设置或取消开机自启。
    fn set_autostart_enabled(&self, enabled: bool) -> PlatformResult<()>;

    /// Windows 的内部版本号。26100 这样的数字用来决定能不能用系统 Mica 背景。
    fn os_build_number(&self) -> u32;

    /// 界面的首选语言，BCP-47 格式，例如 `zh-CN`、`en-US`。
    fn system_language(&self) -> String;

    /// 系统的应用深浅色偏好是不是浅色。读不到（值不存在）时按浅色处理，
    /// 与 Windows 11 新装机的默认一致。
    fn system_prefers_light(&self) -> bool;

    // ---- 路径与排序 ----

    /// 数据目录。实现不负责创建它们。
    fn data_dirs(&self) -> PlatformResult<DataDirs>;

    /// 按中文习惯比较两个名称，拼音序，不区分大小写。必须是全序：对任何输入，
    /// `compare(a, b)` 与 `compare(b, a)` 方向相反，相等时两边都是 [`Ordering::Equal`]。
    fn compare_names(&self, a: &str, b: &str) -> Ordering;
}

/// 检查一个实现有没有违反契约里只读方法的规定，返回每一条违反的说明，空表示全部符合。
///
/// 给各个实现的测试用，见 [`crate::fake`] 里的示例。只调用没有副作用的方法。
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

    // 只要求不 panic
    let _ = platform.foreground_is_fullscreen();
    let _ = platform.foreground_process_name();
    let _ = platform.foreground_is_ours();
    let _ = platform.cursor_position();

    problems
}

/// 显示器列表的规定：至少一块、恰好一块主屏、宽高与缩放系数都为正。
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

/// 数据目录的规定：三个目录都非空且互不相同。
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

/// 名称比较函数的规定：全序、反对称、自反、不区分大小写。样例覆盖中英文混排与空串。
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
            // 只对非空的输入要求大小写不敏感：空串与空串由上一条"应当相等"管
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
        // 副屏坐标为负、缩放为小数都正常
        let two = [
            monitor(2560, 1440, 1.0, true),
            monitor(1920, 1080, 1.5, false),
        ];
        assert!(monitor_violations(&two).is_empty());
    }

    #[test]
    fn monitor_rules_catch_a_zero_width_and_a_zero_height_separately() {
        let zero_width = monitor_violations(&[monitor(0, 1080, 1.0, true)]);
        assert_eq!(zero_width.len(), 1, "{zero_width:?}");
        assert!(zero_width[0].contains("宽高要为正"));

        let zero_height = monitor_violations(&[monitor(1920, 0, 1.0, true)]);
        assert_eq!(zero_height.len(), 1, "{zero_height:?}");
        assert!(zero_height[0].contains("宽高要为正"));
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
        let same = "data_dirs 的三个目录不该相同";
        assert_eq!(
            data_dir_violations(&dirs("C:\\a", "C:\\a", "C:\\c")),
            [same]
        );
        assert_eq!(
            data_dir_violations(&dirs("C:\\a", "C:\\b", "C:\\b")),
            [same]
        );
        assert_eq!(
            data_dir_violations(&dirs("C:\\a", "C:\\b", "C:\\a")),
            [same]
        );
    }

    #[test]
    fn data_dir_rules_name_the_empty_directory() {
        // 另两个目录保持不同，免得顺带触发"目录相同"的规则
        assert_eq!(
            data_dir_violations(&dirs("", "C:\\b", "C:\\c")),
            ["data_dirs 的 config 目录不该是空的"]
        );
        assert_eq!(
            data_dir_violations(&dirs("C:\\a", "C:\\b", "")),
            ["data_dirs 的 logs 目录不该是空的"]
        );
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
        // 永远说"小于"：既不反对称，自反也不成立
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
