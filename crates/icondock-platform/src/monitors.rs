//! 枚举显示器：位置大小、缩放系数、是否主屏。

use core::ffi::c_void;

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use crate::util::to_rect;
use icondock_core::platform::{Monitor, PlatformError, PlatformResult};

pub(crate) fn monitors() -> PlatformResult<Vec<Monitor>> {
    // 结果列表指针经 lparam 传给回调，不用全局变量，多线程同时调用才不会互相覆盖
    let mut handles: Vec<usize> = Vec::new();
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
    unsafe {
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            let hmon = HMONITOR(handle as *mut c_void);
            let mut miex = MONITORINFOEXW::default();
            miex.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            // MONITORINFOEXW 第一个字段就是 MONITORINFO，可以直接当后者传给系统
            if !GetMonitorInfoW(hmon, &mut miex as *mut _ as *mut MONITORINFO).as_bool() {
                continue;
            }
            let info = &miex.monitorInfo;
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

unsafe extern "system" fn collect_monitor(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> windows::core::BOOL {
    let handles = &mut *(lparam.0 as *mut Vec<usize>);
    handles.push(hmon.0 as usize);
    windows::core::BOOL(1)
}
