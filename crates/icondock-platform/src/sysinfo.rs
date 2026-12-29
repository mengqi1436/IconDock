//! 系统信息：版本号、界面语言、鼠标位置、数据目录、名称排序。

use std::cmp::Ordering;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::core::{s, w};
use windows::Win32::Foundation::POINT;
use windows::Win32::Globalization::{
    CompareStringEx, GetUserDefaultUILanguage, LCIDToLocaleName, CSTR_EQUAL, NORM_IGNORECASE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::KEY_READ;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::registry;
use crate::util::utf16_buf_to_string;
use icondock_core::platform::{DataDirs, PlatformError, PlatformResult, Point};

/// Windows 内部版本号（如 26100），用来判断系统有没有 Mica 这类新特性。
/// 版本号运行期间不变，查一次缓存起来。
pub(crate) fn os_build_number() -> u32 {
    static CACHED: OnceLock<u32> = OnceLock::new();
    *CACHED.get_or_init(query_build_number)
}

/// 系统应用是不是浅色模式：读 `Themes\Personalize` 下的 `AppsUseLightTheme`（Win10 1809 起），
/// 读不到时默认按浅色处理。
pub(crate) fn system_prefers_light() -> bool {
    registry::open_key(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        KEY_READ,
    )
    .ok()
    .and_then(|hkey| {
        let value = registry::read_dword(hkey, "AppsUseLightTheme");
        registry::close_key(hkey);
        value
    })
    .map(|v| v == 1)
    .unwrap_or(true)
}

fn query_build_number() -> u32 {
    // 不用 GetVersionExW：它受程序清单影响会谎报旧版本号。RtlGetVersion 在 ntdll.dll 里，
    // 直接从 ntdll 动态取地址调用，免得为它在 windows crate 里多开一个 Wdk feature
    unsafe {
        if let Ok(ntdll) = LoadLibraryW(w!("ntdll.dll")) {
            if let Some(proc_addr) = GetProcAddress(ntdll, s!("RtlGetVersion")) {
                let rtl_get_version: unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32 =
                    std::mem::transmute(proc_addr);
                let mut info = OSVERSIONINFOW {
                    dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
                    ..Default::default()
                };
                rtl_get_version(&mut info);
                if info.dwBuildNumber != 0 {
                    return info.dwBuildNumber;
                }
            }
        }
    }
    // 兜底读注册表，尽量不返回 0
    build_number_from_registry().unwrap_or(0)
}

/// 从注册表读 `CurrentBuildNumber`（REG_SZ）。
fn build_number_from_registry() -> Option<u32> {
    let hkey =
        registry::open_key("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", KEY_READ).ok()?;
    let text = registry::read_string(hkey, "CurrentBuildNumber");
    registry::close_key(hkey);
    text.and_then(|t| t.trim().parse::<u32>().ok())
}

/// 界面的首选语言，BCP-47 格式（`zh-CN`、`en-US`）。
pub(crate) fn system_language() -> String {
    unsafe {
        let langid = GetUserDefaultUILanguage() as u32;
        let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
        let n = LCIDToLocaleName(langid, Some(&mut buf), 0);
        if n > 0 {
            return utf16_buf_to_string(&buf[..n as usize]);
        }
    }
    // 转换失败时退回通用的未知语言标记，保证返回值非空且格式合法
    "und".to_owned()
}

/// 鼠标位置（物理像素）。
pub(crate) fn cursor_position() -> Option<Point> {
    let mut p = POINT::default();
    if unsafe { GetCursorPos(&mut p) }.is_ok() {
        Some(Point { x: p.x, y: p.y })
    } else {
        None
    }
}

/// 数据目录路径，只拼路径不创建目录。
pub(crate) fn data_dirs() -> PlatformResult<DataDirs> {
    let appdata = std::env::var_os("APPDATA")
        .ok_or_else(|| PlatformError::System("环境变量 APPDATA 未设置".to_owned()))?;
    let local = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| PlatformError::System("环境变量 LOCALAPPDATA 未设置".to_owned()))?;
    Ok(DataDirs {
        config: PathBuf::from(appdata).join("IconDock"),
        local: PathBuf::from(&local).join("IconDock"),
        logs: PathBuf::from(local).join("IconDock").join("logs"),
    })
}

/// 按中文拼音序比较名称，不区分大小写。`CompareStringEx` 返回 0 表示调用失败，退回字符串默认比较。
pub(crate) fn compare_names(a: &str, b: &str) -> Ordering {
    let wa: Vec<u16> = a.encode_utf16().collect();
    let wb: Vec<u16> = b.encode_utf16().collect();
    let result =
        unsafe { CompareStringEx(w!("zh-CN"), NORM_IGNORECASE, &wa, &wb, None, None, None) };
    if result.0 == 0 {
        return a.cmp(b);
    }
    if result.0 < CSTR_EQUAL.0 {
        Ordering::Less
    } else if result.0 > CSTR_EQUAL.0 {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}
