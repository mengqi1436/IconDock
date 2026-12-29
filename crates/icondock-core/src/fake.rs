//! [`Platform`] 的内存假实现：不碰文件系统、注册表和窗口，状态全放在内存里供测试安排场景。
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

#[derive(Debug, Clone, PartialEq)]
pub struct FakeState {
    pub library: Vec<ScannedTarget>,
    /// `None` 表示快捷方式目标为空；表里没有的路径算文件不存在。
    pub shortcut_targets: HashMap<PathBuf, Option<PathBuf>>,
    /// 没配这项时回退用 `shortcut_targets` 拼结果。
    pub shortcut_infos: HashMap<PathBuf, Option<ShortcutInfo>>,
    pub icons: HashMap<Target, RgbaIcon>,
    pub fullscreen: bool,
    pub foreground_process: Option<String>,
    pub foreground_ours: bool,
    pub monitors: Vec<Monitor>,
    pub cursor: Option<Point>,
    pub desktop_icons_hidden: bool,
    pub autostart: bool,
    pub hibernate: bool,
    pub os_build: u32,
    pub language: String,
    pub prefers_light: bool,
    pub dirs: Option<DataDirs>,
    pub launches: Vec<LaunchRequest>,
    pub tools: Vec<SystemTool>,
    pub picked_file: Option<PathBuf>,
    pub picked_folder: Option<PathBuf>,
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
            // Windows 11 24H2，够新所以默认支持 Mica 背景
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
        // 假实现不查拼音只按小写码点比；不能再看原文，否则又变成区分大小写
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
        let platform = FakePlatform::new(FakeState::default());
        assert!(!platform.foreground_is_ours());
        let platform = FakePlatform::new(FakeState {
            foreground_ours: true,
            ..Default::default()
        });
        assert!(platform.foreground_is_ours());
    }

    #[test]
    fn pickers_return_the_arranged_choice_or_cancel() {
        let platform = FakePlatform::new(FakeState::default());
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
