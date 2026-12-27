//! 零散的小工具：UTF-16 缓冲转字符串、Win32 错误码转中文说明、RECT 转契约矩形。

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_EXE_FORMAT, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND,
    ERROR_PATH_NOT_FOUND, RECT, WIN32_ERROR,
};

use icondock_core::platform::Rect;

/// 把以 `\0` 结尾的 UTF-16 缓冲转成 `String`。
pub(crate) fn utf16_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// 把 `PWSTR`（以 `\0` 结尾）转成 `String`。
pub(crate) unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.as_ptr().is_null() {
        String::new()
    } else {
        p.to_string().unwrap_or_default()
    }
}

/// 把 Win32 错误码转成一句能直接给用户看的中文说明。
///
/// 系统自带 `FormatMessageW` 能拿本地化消息，但它的绑定在未启用的 feature 里，
/// 这里手工映射启动场景下常见的错误码，其余给出错误码本身。
pub(crate) fn win32_error_message(code: WIN32_ERROR) -> String {
    match code {
        ERROR_FILE_NOT_FOUND => "文件不存在".to_owned(),
        ERROR_PATH_NOT_FOUND => "路径不存在".to_owned(),
        ERROR_ACCESS_DENIED => "没有权限执行该操作".to_owned(),
        ERROR_BAD_EXE_FORMAT => "该文件不是有效的可执行程序".to_owned(),
        // 目标不存在时 ShellExecuteExW 也返回这个码，含义只是"已取消"，见方案 4.3
        ERROR_CANCELLED => "操作已取消".to_owned(),
        other => format!("系统错误码 {}", other.0),
    }
}

/// RECT → 契约的 Rect。
pub(crate) fn to_rect(r: &RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}
