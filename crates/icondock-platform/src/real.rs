//! `Platform` 的真实实现：无状态，每个方法直接转发到对应的功能模块。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use icondock_core::model::SystemTool;
use icondock_core::platform::{
    DataDirs, LaunchRequest, Monitor, Platform, PlatformResult, Point, RgbaIcon, ScannedTarget,
    ShortcutInfo, Target,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct RealPlatform;

impl Platform for RealPlatform {
    fn scan_library(&self) -> PlatformResult<Vec<ScannedTarget>> {
        crate::scan::scan_library()
    }

    fn shortcut_target(&self, path: &Path) -> PlatformResult<Option<PathBuf>> {
        crate::scan::shortcut_target(path)
    }

    fn shortcut_info(&self, path: &Path) -> PlatformResult<Option<ShortcutInfo>> {
        crate::scan::shortcut_info(path)
    }

    fn icon(&self, target: &Target, size: u32) -> PlatformResult<Option<RgbaIcon>> {
        crate::icon::icon(target, size)
    }

    fn launch(&self, request: &LaunchRequest) -> PlatformResult<()> {
        crate::launch::launch(request)
    }

    fn run_system_tool(&self, tool: SystemTool) -> PlatformResult<()> {
        crate::launch::run_system_tool(tool)
    }

    fn hibernate_available(&self) -> bool {
        crate::power::hibernate_available()
    }

    fn pick_file(&self, filter: &str) -> PlatformResult<Option<PathBuf>> {
        crate::dialog::pick_file(filter)
    }

    fn pick_folder(&self) -> PlatformResult<Option<PathBuf>> {
        crate::dialog::pick_folder()
    }

    fn foreground_is_fullscreen(&self) -> bool {
        crate::fullscreen::foreground_is_fullscreen()
    }

    fn foreground_process_name(&self) -> Option<String> {
        crate::fullscreen::foreground_process_name()
    }

    fn foreground_is_ours(&self) -> bool {
        crate::fullscreen::foreground_is_ours()
    }

    fn monitors(&self) -> PlatformResult<Vec<Monitor>> {
        crate::monitors::monitors()
    }

    fn cursor_position(&self) -> Option<Point> {
        crate::sysinfo::cursor_position()
    }

    fn desktop_icons_hidden(&self) -> PlatformResult<bool> {
        crate::desktop_icons::desktop_icons_hidden()
    }

    fn set_desktop_icons_hidden(&self, hidden: bool) -> PlatformResult<()> {
        crate::desktop_icons::set_desktop_icons_hidden(hidden)
    }

    fn autostart_enabled(&self) -> PlatformResult<bool> {
        crate::autostart::autostart_enabled()
    }

    fn set_autostart_enabled(&self, enabled: bool) -> PlatformResult<()> {
        crate::autostart::set_autostart_enabled(enabled)
    }

    fn os_build_number(&self) -> u32 {
        crate::sysinfo::os_build_number()
    }

    fn system_language(&self) -> String {
        crate::sysinfo::system_language()
    }

    fn system_prefers_light(&self) -> bool {
        crate::sysinfo::system_prefers_light()
    }

    fn data_dirs(&self) -> PlatformResult<DataDirs> {
        crate::sysinfo::data_dirs()
    }

    fn compare_names(&self, a: &str, b: &str) -> Ordering {
        crate::sysinfo::compare_names(a, b)
    }
}
