//! [`Platform`] 的内存假实现。
//!
//! 不碰文件系统、注册表和窗口，全部状态都在内存里。核心逻辑的单元测试用它安排场景，
//! 界面层在真实平台层完成之前也靠它并行开发。
//!
//! ```
//! use icondock_core::platform::Platform;
//! use icondock_core::fake::{FakePlatform, FakeState};
//!
//! let platform = FakePlatform::new(FakeState::default());
//! assert_eq!(platform.foreground_is_fullscreen(), false);
//! ```

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::model::{SystemTool, Target};
use crate::platform::{
    DataDirs, LaunchRequest, Monitor, Platform, PlatformError, PlatformResult, Point, Rect,
    RgbaIcon, ScannedTarget, ShortcutInfo,
};

/// 假实现背后的全部状态。测试直接改它来安排场景，读它来核对调用。
#[derive(Debug, Clone, PartialEq)]
pub struct FakeState {
    pub library: Vec<ScannedTarget>,
    /// 快捷方式的路径到它解析出的目标。值为 `None` 表示目标为空的快捷方式。
    /// 不在表里的路径视为文件不存在。
    pub shortcut_targets: HashMap<PathBuf, Option<PathBuf>>,
    /// 快捷方式的完整解析结果（带参数与工作目录）。不在表里时回退 `shortcut_targets`。
    pub shortcut_infos: HashMap<PathBuf, Option<ShortcutInfo>>,
    /// 按目标配好的图标。没配的目标取不到图标。
    pub icons: HashMap<Target, RgbaIcon>,
    pub fullscreen: bool,
    /// 前台进程的可执行文件名，与 `fullscreen` 无关，可以分别安排
    pub foreground_process: Option<String>,
    /// 前台窗口是不是本进程的（面板弹出的菜单、对话框算，别的程序不算）
    pub foreground_ours: bool,
    pub monitors: Vec<Monitor>,
    pub cursor: Option<Point>,
    pub desktop_icons_hidden: bool,
    pub autostart: bool,
    pub hibernate: bool,
    pub os_build: u32,
    pub language: String,
    /// system_prefers_light 返回的值，测试按需设置
    pub prefers_light: bool,
    pub dirs: Option<DataDirs>,
    /// 按先后顺序记下的启动请求
    pub launches: Vec<LaunchRequest>,
    /// 按先后顺序记下的系统工具调用
    pub tools: Vec<SystemTool>,
    /// "打开文件"对话框将返回的文件，`None` 相当于用户取消
    pub picked_file: Option<PathBuf>,
    /// "选择文件夹"对话框将返回的文件夹，`None` 相当于用户取消
    pub picked_folder: Option<PathBuf>,
    /// "打开文件"对话框每次收到过的过滤器，按先后顺序
    pub file_filters: Vec<String>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            library: Vec::new(),
            shortcut_targets: HashMap::new(),
            shortcut_infos: HashMap::new(),
            icons: HashMap::new(),
            fullscreen: false,
            foreground_process: Some("explorer.exe".to_owned()),
            foreground_ours: false,
            // 一块 1920x1080、缩放 100% 的主屏
            monitors: vec![Monitor {
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                scale_factor: 1.0,
                is_primary: true,
            }],
            cursor: Some(Point { x: 960, y: 540 }),
            desktop_icons_hidden: false,
            autostart: false,
            hibernate: true,
            // Windows 11 24H2 的内部版本号，支持系统 Mica 背景
            os_build: 26100,
            language: "zh-CN".to_owned(),
            prefers_light: true,
            dirs: None,
            launches: Vec::new(),
            tools: Vec::new(),
            picked_file: None,
            picked_folder: None,
            file_filters: Vec::new(),
        }
    }
}

/// [`Platform`] 的内存假实现。
#[derive(Debug, Default)]
pub struct FakePlatform {
    state: Mutex<FakeState>,
}

impl FakePlatform {
    pub fn new(state: FakeState) -> Self {
        Self {
            state: Mutex::new(state),
        }
    }

    /// 拿到可改的状态。测试里用来安排场景。
    pub fn with_state<R>(&self, change: impl FnOnce(&mut FakeState) -> R) -> R {
        change(&mut lock(&self.state))
    }

    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.with_state(|state| state.fullscreen = fullscreen);
    }

    pub fn set_foreground_process(&self, process: Option<String>) {
        self.with_state(|state| state.foreground_process = process);
    }

    pub fn set_cursor(&self, cursor: Option<Point>) {
        self.with_state(|state| state.cursor = cursor);
    }

    pub fn set_hibernate_available(&self, available: bool) {
        self.with_state(|state| state.hibernate = available);
    }

    /// 之前有没有执行过某项系统工具。
    pub fn ran_tool(&self, tool: SystemTool) -> bool {
        lock(&self.state).tools.contains(&tool)
    }
}

// 某个测试断言失败后锁会带毒，不让后面的断言跟着失败
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Platform for FakePlatform {
    fn scan_library(&self) -> PlatformResult<Vec<ScannedTarget>> {
        Ok(lock(&self.state).library.clone())
    }

    fn shortcut_target(&self, path: &Path) -> PlatformResult<Option<PathBuf>> {
        lock(&self.state)
            .shortcut_targets
            .get(path)
            .cloned()
            .ok_or_else(|| PlatformError::NotFound(path.display().to_string()))
    }

    fn shortcut_info(&self, path: &Path) -> PlatformResult<Option<ShortcutInfo>> {
        let state = lock(&self.state);
        if let Some(info) = state.shortcut_infos.get(path) {
            return Ok(info.clone());
        }
        drop(state);
        self.shortcut_target(path).map(|target| {
            target.map(|target| ShortcutInfo {
                target,
                args: None,
                working_dir: None,
            })
        })
    }

    fn icon(&self, target: &Target, _size: u32) -> PlatformResult<Option<RgbaIcon>> {
        Ok(lock(&self.state).icons.get(target).cloned())
    }

    fn launch(&self, request: &LaunchRequest) -> PlatformResult<()> {
        if request.run_as_admin
            && !matches!(request.target, Target::Lnk { .. } | Target::File { .. })
        {
            return Err(PlatformError::Unsupported(
                "只有快捷方式和文件能以管理员身份运行".to_owned(),
            ));
        }
        lock(&self.state).launches.push(request.clone());
        Ok(())
    }

    fn run_system_tool(&self, tool: SystemTool) -> PlatformResult<()> {
        if tool == SystemTool::Hibernate && !lock(&self.state).hibernate {
            return Err(PlatformError::Unsupported(
                "这台机器没有开启休眠".to_owned(),
            ));
        }
        lock(&self.state).tools.push(tool);
        Ok(())
    }

    fn hibernate_available(&self) -> bool {
        lock(&self.state).hibernate
    }

    fn pick_file(&self, filter: &str) -> PlatformResult<Option<PathBuf>> {
        let mut state = lock(&self.state);
        state.file_filters.push(filter.to_owned());
        Ok(state.picked_file.clone())
    }

    fn pick_folder(&self) -> PlatformResult<Option<PathBuf>> {
        Ok(lock(&self.state).picked_folder.clone())
    }

    fn foreground_is_fullscreen(&self) -> bool {
        lock(&self.state).fullscreen
    }

    fn foreground_process_name(&self) -> Option<String> {
        lock(&self.state).foreground_process.clone()
    }

    fn foreground_is_ours(&self) -> bool {
        lock(&self.state).foreground_ours
    }

    fn monitors(&self) -> PlatformResult<Vec<Monitor>> {
        Ok(lock(&self.state).monitors.clone())
    }

    fn cursor_position(&self) -> Option<Point> {
        lock(&self.state).cursor
    }

    fn desktop_icons_hidden(&self) -> PlatformResult<bool> {
        Ok(lock(&self.state).desktop_icons_hidden)
    }

    fn set_desktop_icons_hidden(&self, hidden: bool) -> PlatformResult<()> {
        lock(&self.state).desktop_icons_hidden = hidden;
        Ok(())
    }

    fn autostart_enabled(&self) -> PlatformResult<bool> {
        Ok(lock(&self.state).autostart)
    }

    fn set_autostart_enabled(&self, enabled: bool) -> PlatformResult<()> {
        lock(&self.state).autostart = enabled;
        Ok(())
    }

    fn os_build_number(&self) -> u32 {
        lock(&self.state).os_build
    }

    fn system_language(&self) -> String {
        lock(&self.state).language.clone()
    }

    fn system_prefers_light(&self) -> bool {
        lock(&self.state).prefers_light
    }

    fn data_dirs(&self) -> PlatformResult<DataDirs> {
        Ok(lock(&self.state).dirs.clone().unwrap_or_else(|| {
            let root = std::env::temp_dir().join("icondock-fake");
            DataDirs {
                config: root.join("roaming"),
                local: root.join("local"),
                logs: root.join("local").join("logs"),
            }
        }))
    }

    fn compare_names(&self, a: &str, b: &str) -> Ordering {
        // 不做拼音，只按小写后的码点序列比较。不能再拿原文分胜负，否则就不满足"不区分大小写"
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::contract_violations;

    fn lnk(path: &str) -> Target {
        Target::Lnk {
            path: path.to_owned(),
            display: Default::default(),
            resolved: None,
        }
    }

    #[test]
    fn default_state_satisfies_contract() {
        let platform = FakePlatform::new(FakeState::default());
        assert_eq!(contract_violations(&platform), Vec::<String>::new());
    }

    #[test]
    fn contract_check_catches_a_broken_implementation() {
        // 检查器自己也要能发现问题，否则"通过"没有意义
        let platform = FakePlatform::new(FakeState {
            monitors: Vec::new(),
            ..Default::default()
        });
        let problems = contract_violations(&platform);
        assert!(
            problems.iter().any(|p| p.contains("至少要有一块")),
            "{problems:?}"
        );

        let platform = FakePlatform::new(FakeState {
            language: String::new(),
            prefers_light: true,
            ..Default::default()
        });
        assert!(contract_violations(&platform)
            .iter()
            .any(|p| p.contains("language")));
    }

    #[test]
    fn scan_returns_the_configured_library() {
        let item = ScannedTarget {
            target: lnk("C:\\a.lnk"),
            name: "a".to_owned(),
            source: crate::platform::LibrarySource::UserStartMenu,
        };
        let platform = FakePlatform::new(FakeState {
            library: vec![item.clone()],
            ..Default::default()
        });
        assert_eq!(platform.scan_library(), Ok(vec![item]));
    }

    #[test]
    fn shortcut_target_tells_empty_apart_from_missing() {
        let present = Path::new("C:\\present.lnk");
        let empty = Path::new("C:\\empty.lnk");
        let platform = FakePlatform::new(FakeState {
            shortcut_targets: HashMap::from([
                (present.to_path_buf(), Some(PathBuf::from("C:\\target.exe"))),
                (empty.to_path_buf(), None),
            ]),
            ..Default::default()
        });
        assert_eq!(
            platform.shortcut_target(present),
            Ok(Some(PathBuf::from("C:\\target.exe")))
        );
        assert_eq!(platform.shortcut_target(empty), Ok(None));
        assert_eq!(
            platform.shortcut_target(Path::new("C:\\missing.lnk")),
            Err(PlatformError::NotFound("C:\\missing.lnk".to_owned()))
        );
    }

    #[test]
    fn icon_is_none_when_not_configured() {
        let platform = FakePlatform::new(FakeState::default());
        assert_eq!(platform.icon(&lnk("C:\\a.lnk"), 64), Ok(None));

        let target = lnk("C:\\a.lnk");
        let icon = RgbaIcon::new(1, 1, vec![1, 2, 3, 4]);
        let platform = FakePlatform::new(FakeState {
            icons: HashMap::from([(target.clone(), icon.clone())]),
            ..Default::default()
        });
        assert_eq!(platform.icon(&target, 64), Ok(Some(icon)));
    }

    #[test]
    fn launch_records_requests_in_order() {
        let platform = FakePlatform::new(FakeState::default());
        let first = LaunchRequest {
            target: lnk("C:\\a.lnk"),
            run_as_admin: false,
            args: None,
            working_dir: None,
        };
        let second = LaunchRequest {
            target: Target::Url {
                url: "https://example.com".to_owned(),
                display: Default::default(),
            },
            run_as_admin: false,
            args: None,
            working_dir: None,
        };
        platform.launch(&first).unwrap();
        platform.launch(&second).unwrap();
        assert_eq!(
            platform.with_state(|state| state.launches.clone()),
            vec![first, second]
        );
    }

    #[test]
    fn launch_rejects_admin_for_targets_that_cannot_be_elevated() {
        let platform = FakePlatform::new(FakeState::default());
        let request = LaunchRequest {
            target: Target::Appx {
                aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned(),
                display: Default::default(),
            },
            run_as_admin: true,
            args: None,
            working_dir: None,
        };
        assert_eq!(
            platform.launch(&request),
            Err(PlatformError::Unsupported(
                "只有快捷方式和文件能以管理员身份运行".to_owned()
            ))
        );
        assert!(platform.with_state(|state| state.launches.is_empty()));

        // 快捷方式可以提权，并且请求被记下来
        let request = LaunchRequest {
            target: lnk("C:\\a.lnk"),
            run_as_admin: true,
            ..request
        };
        platform.launch(&request).unwrap();
        assert_eq!(platform.with_state(|state| state.launches.len()), 1);
    }

    #[test]
    fn system_tools_are_recorded_and_hibernate_follows_availability() {
        let platform = FakePlatform::new(FakeState::default());
        platform.run_system_tool(SystemTool::Lock).unwrap();
        assert!(platform.ran_tool(SystemTool::Lock));
        assert!(!platform.ran_tool(SystemTool::Reboot));

        platform.set_hibernate_available(false);
        assert!(!platform.hibernate_available());
        assert_eq!(
            platform.run_system_tool(SystemTool::Hibernate),
            Err(PlatformError::Unsupported(
                "这台机器没有开启休眠".to_owned()
            ))
        );
        assert!(!platform.ran_tool(SystemTool::Hibernate));
    }

    #[test]
    fn foreground_ownership_follows_the_arranged_scene() {
        // 默认前台是别的程序
        let platform = FakePlatform::new(FakeState::default());
        assert!(!platform.foreground_is_ours());
        // 安排成"前台是面板弹出的菜单"
        let platform = FakePlatform::new(FakeState {
            foreground_ours: true,
            ..Default::default()
        });
        assert!(platform.foreground_is_ours());
    }

    #[test]
    fn pickers_return_the_arranged_choice_or_cancel() {
        let platform = FakePlatform::new(FakeState::default());
        // 没安排选择结果，相当于用户取消了
        assert_eq!(platform.pick_file("程序|*.exe"), Ok(None));
        assert_eq!(platform.pick_folder(), Ok(None));

        let platform = FakePlatform::new(FakeState {
            picked_file: Some(PathBuf::from("C:\\Tools\\App.exe")),
            picked_folder: Some(PathBuf::from("D:\\Games")),
            ..Default::default()
        });
        assert_eq!(
            platform.pick_file("程序|*.exe;*.lnk"),
            Ok(Some(PathBuf::from("C:\\Tools\\App.exe")))
        );
        assert_eq!(platform.pick_folder(), Ok(Some(PathBuf::from("D:\\Games"))));
        // 过滤器原样传到了对话框
        assert_eq!(
            platform.with_state(|state| state.file_filters.clone()),
            ["程序|*.exe;*.lnk"]
        );
    }

    #[test]
    fn fullscreen_and_cursor_follow_the_arranged_scene() {
        let platform = FakePlatform::new(FakeState::default());
        assert!(!platform.foreground_is_fullscreen());
        assert_eq!(platform.cursor_position(), Some(Point { x: 960, y: 540 }));

        platform.set_fullscreen(true);
        platform.set_cursor(None);
        assert!(platform.foreground_is_fullscreen());
        assert_eq!(platform.cursor_position(), None);
    }

    #[test]
    fn foreground_process_is_independent_of_fullscreen() {
        let platform = FakePlatform::new(FakeState::default());
        assert_eq!(
            platform.foreground_process_name(),
            Some("explorer.exe".to_owned())
        );

        // 全屏与否和前台是谁是两件事：排了全屏，进程名不变
        platform.set_fullscreen(true);
        assert_eq!(
            platform.foreground_process_name(),
            Some("explorer.exe".to_owned())
        );

        platform.set_foreground_process(Some("Game.exe".to_owned()));
        assert_eq!(
            platform.foreground_process_name(),
            Some("Game.exe".to_owned())
        );
        platform.set_foreground_process(None);
        assert_eq!(platform.foreground_process_name(), None);
    }

    #[test]
    fn toggles_round_trip_and_start_off() {
        let platform = FakePlatform::new(FakeState::default());
        assert_eq!(platform.desktop_icons_hidden(), Ok(false));
        assert_eq!(platform.autostart_enabled(), Ok(false));

        platform.set_desktop_icons_hidden(true).unwrap();
        platform.set_autostart_enabled(true).unwrap();
        assert_eq!(platform.desktop_icons_hidden(), Ok(true));
        assert_eq!(platform.autostart_enabled(), Ok(true));
    }

    #[test]
    fn data_dirs_are_three_distinct_directories() {
        let platform = FakePlatform::new(FakeState::default());
        let dirs = platform.data_dirs().unwrap();
        assert_ne!(dirs.config, dirs.local);
        assert_ne!(dirs.local, dirs.logs);
        assert!(dirs.config.ends_with("icondock-fake\\roaming"));
    }
}
