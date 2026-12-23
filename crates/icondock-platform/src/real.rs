//! [`Platform`](icondock_core::platform::Platform) 的真实实现。
//!
//! 每个方法转到对应的功能模块。M0 阶段全部返回"未实现"，由 M2 填充。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use icondock_core::model::SystemTool;
use icondock_core::platform::{
    DataDirs, LaunchRequest, Monitor, Platform, PlatformError, PlatformResult, Point, RgbaIcon,
    ScannedTarget, Target,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct RealPlatform;

/// M0 骨架里还没接上的方法统一的返回值
fn not_yet(what: &str) -> PlatformError {
    PlatformError::Unsupported(format!("尚未实现：{what}"))
}

impl Platform for RealPlatform {
    fn scan_library(&self) -> PlatformResult<Vec<ScannedTarget>> {
        Err(not_yet("扫描应用库"))
    }

    fn shortcut_target(&self, path: &Path) -> PlatformResult<Option<PathBuf>> {
        Err(not_yet(&format!("解析快捷方式 {}", path.display())))
    }

    fn icon(&self, _target: &Target, _size: u32) -> PlatformResult<Option<RgbaIcon>> {
        Err(not_yet("取图标"))
    }

    fn launch(&self, _request: &LaunchRequest) -> PlatformResult<()> {
        Err(not_yet("启动"))
    }

    fn run_system_tool(&self, _tool: SystemTool) -> PlatformResult<()> {
        Err(not_yet("系统工具"))
    }

    fn hibernate_available(&self) -> bool {
        false
    }

    fn foreground_is_fullscreen(&self) -> bool {
        false
    }

    fn foreground_process_name(&self) -> Option<String> {
        None
    }

    fn monitors(&self) -> PlatformResult<Vec<Monitor>> {
        Err(not_yet("显示器列表"))
    }

    fn cursor_position(&self) -> Option<Point> {
        None
    }

    fn desktop_icons_hidden(&self) -> PlatformResult<bool> {
        Err(not_yet("读取桌面图标状态"))
    }

    fn set_desktop_icons_hidden(&self, _hidden: bool) -> PlatformResult<()> {
        Err(not_yet("隐藏桌面图标"))
    }

    fn autostart_enabled(&self) -> PlatformResult<bool> {
        Err(not_yet("读取开机自启"))
    }

    fn set_autostart_enabled(&self, _enabled: bool) -> PlatformResult<()> {
        Err(not_yet("设置开机自启"))
    }

    fn os_build_number(&self) -> u32 {
        0
    }

    fn system_language(&self) -> String {
        String::new()
    }

    fn data_dirs(&self) -> PlatformResult<DataDirs> {
        Err(not_yet("数据目录"))
    }

    fn compare_names(&self, _a: &str, _b: &str) -> Ordering {
        Ordering::Equal
    }
}
