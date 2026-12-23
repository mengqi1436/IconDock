//! 显示器枚举：矩形、缩放系数、是否主屏。
//!
//! 写法来自 W3 探针的 `probe_monitors`：`EnumDisplayMonitors` 回调收集句柄，
//! 再逐个 `GetMonitorInfoW` 与 `GetDpiForMonitor`。

use core::ffi::c_void;

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use icondock_core::platform::{Monitor, PlatformError, PlatformResult, Rect};

/// 枚举全部显示器。至少一块；契约检查由调用方（`contract_violations`）负责。
pub(crate) fn monitors() -> PlatformResult<Vec<Monitor>> {
    // 句柄交给调用方自己的列表收集：列表的指针通过 lparam 传给回调，
    // 不用全局状态，这样多个线程同时调用也不会互相抹掉对方的结果
    let mut handles: Vec<usize> = Vec::new();
    // 安全性：handles 在本函数内一直存活；回调是 system ABI 的静态函数，只写这个列表
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut handles as *mut Vec<usize> as isize),
        );
    }
    if handles.is_empty() {
        return Err(PlatformError::System("没有找到任何显示器".to_owned()));
    }
    // 安全性：GetMonitorInfoW 与 GetDpiForMonitor 只写传入的结构体与变量
    unsafe {
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            let hmon = HMONITOR(handle as *mut c_void);
            let mut miex = MONITORINFOEXW::default();
            miex.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            // GetMonitorInfoW 接受 MONITORINFOEXW（首字段是 MONITORINFO，兼容）
            if !GetMonitorInfoW(hmon, &mut miex as *mut _ as *mut MONITORINFO).as_bool() {
                continue;
            }
            let info = &miex.monitorInfo;
            // 有效 DPI 换算缩放系数：96 -> 1.0，120 -> 1.25，144 -> 1.5，192 -> 2.0
            let mut dpi_x = 0u32;
            let mut dpi_y = 0u32;
            let scale = match GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) {
                Ok(()) if dpi_x > 0 => dpi_x as f64 / 96.0,
                _ => 1.0,
            };
            out.push(Monitor {
                bounds: to_rect(&info.rcMonitor),
                scale_factor: scale,
                is_primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        if out.is_empty() {
            return Err(PlatformError::System("无法读取显示器信息".to_owned()));
        }
        Ok(out)
    }
}

/// 枚举回调：把句柄值放进 lparam 指向的列表。
unsafe extern "system" fn collect_monitor(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> windows::core::BOOL {
    // 安全性：lparam 就是调用方传进来的那个列表的指针，枚举期间一直有效
    let handles = &mut *(lparam.0 as *mut Vec<usize>);
    handles.push(hmon.0 as usize);
    // 继续枚举
    windows::core::BOOL(1)
}

/// RECT → 契约的 Rect。
fn to_rect(r: &RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}
