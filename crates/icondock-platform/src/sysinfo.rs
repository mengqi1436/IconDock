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

/// Windows 内部版本号。26100 这样的数字用来决定能不能用系统 Mica 背景（方案第 5 节）。
/// 进程存活期间不会变，第一次查到后缓存起来：每次唤出面板都会走到这里。
pub(crate) fn os_build_number() -> u32 {
    static CACHED: OnceLock<u32> = OnceLock::new();
    *CACHED.get_or_init(query_build_number)
}

/// 系统的应用深浅色偏好是不是浅色。读 `HKCU\Control Panel\Desktop\Colors` 旁的
/// `AppsUseLightTheme`（Windows 10 1809 起存在），值缺省时按浅色处理，
/// 与 Windows 11 新装机的默认一致。用户在系统设置里切换深浅色后，值立即变化。
pub(crate) fn system_prefers_light() -> bool {
    // 安全性：只读一个注册表值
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
    // RtlGetVersion 在 windows crate 的 Wdk 命名空间里（需要未启用的 Wdk feature），
    // 所以按惯例直接从 ntdll.dll 动态取函数指针调用，不引入新 feature
    unsafe {
        if let Ok(ntdll) = LoadLibraryW(w!("ntdll.dll")) {
            if let Some(proc_addr) = GetProcAddress(ntdll, s!("RtlGetVersion")) {
                // 安全性：ntdll!RtlGetVersion 的签名固定为 fn(*mut OSVERSIONINFOW) -> i32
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
    // 兜底：注册表里的 CurrentBuildNumber。ntdll 加载失败几乎不可能，这条只为不返回 0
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
    // 安全性：GetUserDefaultUILanguage / LCIDToLocaleName 都无副作用
    unsafe {
        let langid = GetUserDefaultUILanguage() as u32;
        let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
        let n = LCIDToLocaleName(langid, Some(&mut buf), 0);
        if n > 0 {
            return utf16_buf_to_string(&buf[..n as usize]);
        }
    }
    // LCIDToLocaleName 失败时给一个合法的 BCP-47 未知语言标记，契约要求非空
    "und".to_owned()
}

/// 鼠标位置，物理像素。取不到（极少见）返回 `None`。
pub(crate) fn cursor_position() -> Option<Point> {
    let mut p = POINT::default();
    // 安全性：GetCursorPos 只写传入的 POINT
    if unsafe { GetCursorPos(&mut p) }.is_ok() {
        Some(Point { x: p.x, y: p.y })
    } else {
        None
    }
}

/// 数据目录（方案 6.1）。不创建目录，创建是使用方的事。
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

/// 按中文习惯比较两个名称：拼音序、不区分大小写（`CompareStringEx`，区域 `zh-CN`）。
///
/// 本机实测 `zh-CN` 的默认排序就是拼音序（W3 探针）。`CompareStringEx` 返回 0 表示
/// 调用失败，此时退回逐字节比较，保证结果仍是一个全序。
pub(crate) fn compare_names(a: &str, b: &str) -> Ordering {
    let wa: Vec<u16> = a.encode_utf16().collect();
    let wb: Vec<u16> = b.encode_utf16().collect();
    // 安全性：CompareStringEx 只读参数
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
