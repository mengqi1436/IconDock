//! 注册表读写的公共辅助，供 `desktop_icons` 与 `autostart` 使用。

use windows::core::HSTRING;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};

use crate::util::utf16_buf_to_string;
use icondock_core::platform::{PlatformError, PlatformResult};

/// 打开 `HKCU` 下的一个子键。
pub(crate) fn open_key(
    sub_key: &str,
    access: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> PlatformResult<HKEY> {
    let sub = HSTRING::from(sub_key);
    let mut hkey = HKEY::default();
    // 安全性：RegOpenKeyExW 只写 hkey 一个输出参数
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &sub, None, access, &mut hkey) };
    if err == ERROR_SUCCESS {
        Ok(hkey)
    } else {
        Err(reg_error("打开注册表键", err, sub_key))
    }
}

/// 打开或创建 `HKCU` 下的一个子键。
pub(crate) fn create_key(
    sub_key: &str,
    access: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> PlatformResult<HKEY> {
    let sub = HSTRING::from(sub_key);
    let mut hkey = HKEY::default();
    // 安全性：RegCreateKeyExW 只写 hkey 与 disposition 两个输出参数
    let err = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &sub,
            None,
            None,
            windows::Win32::System::Registry::REG_OPTION_NON_VOLATILE,
            access,
            None,
            &mut hkey,
            None,
        )
    };
    if err == ERROR_SUCCESS {
        Ok(hkey)
    } else {
        Err(reg_error("创建注册表键", err, sub_key))
    }
}

/// 关闭注册表键，忽略失败（键句柄泄漏对常驻进程影响极小，失败多为重复关闭）。
pub(crate) fn close_key(hkey: HKEY) {
    // 安全性：hkey 来自本模块内打开的键
    let _ = unsafe { RegCloseKey(hkey) };
}

/// 读一个 DWORD 值。值不存在或类型不对时返回 `None`（调用方按默认值处理）。
pub(crate) fn read_dword(hkey: HKEY, value: &str) -> Option<u32> {
    let name = HSTRING::from(value);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut buf = [0u8; 4];
    let mut len = buf.len() as u32;
    // 安全性：RegQueryValueExW 只写传入的缓冲
    let err = unsafe {
        RegQueryValueExW(
            hkey,
            &name,
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if err == ERROR_SUCCESS && value_type == REG_DWORD && len == 4 {
        Some(u32::from_le_bytes(buf))
    } else {
        None
    }
}

/// 读一个字符串（REG_SZ）值。值不存在或类型不对时返回 `None`。
pub(crate) fn read_string(hkey: HKEY, value: &str) -> Option<String> {
    let name = HSTRING::from(value);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut buf = [0u8; 2048];
    let mut len = buf.len() as u32;
    // 安全性：RegQueryValueExW 只写传入的缓冲
    let err = unsafe {
        RegQueryValueExW(
            hkey,
            &name,
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if err != ERROR_SUCCESS || value_type != REG_SZ {
        return None;
    }
    let len = (len as usize).min(buf.len());
    let u16s: Vec<u16> = buf[..len]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    Some(utf16_buf_to_string(&u16s))
}

/// 写一个 DWORD 值。
pub(crate) fn write_dword(hkey: HKEY, value: &str, data: u32) -> PlatformResult<()> {
    let name = HSTRING::from(value);
    let bytes = data.to_le_bytes();
    // 安全性：RegSetValueExW 只读传入的缓冲
    let err = unsafe { RegSetValueExW(hkey, &name, None, REG_DWORD, Some(&bytes)) };
    if err == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(reg_error("写入注册表值", err, value))
    }
}

/// 写一个字符串（REG_SZ）值。
pub(crate) fn write_string(hkey: HKEY, value: &str, data: &str) -> PlatformResult<()> {
    let name = HSTRING::from(value);
    let mut bytes: Vec<u8> = data.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    // REG_SZ 要求以 \0 结尾
    bytes.extend_from_slice(&[0, 0]);
    // 安全性：RegSetValueExW 只读传入的缓冲
    let err = unsafe { RegSetValueExW(hkey, &name, None, REG_SZ, Some(&bytes)) };
    if err == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(reg_error("写入注册表值", err, value))
    }
}

/// 注册表操作出错时的统一错误：值不存在转成 [`PlatformError::NotFound`]，其余转成
/// [`PlatformError::System`]，说明里带上 Win32 错误码方便排查。
pub(crate) fn reg_error(
    action: &str,
    err: windows::Win32::Foundation::WIN32_ERROR,
    what: &str,
) -> PlatformError {
    let text = format!("{action}“{what}”失败（Win32 错误码 {}）", err.0);
    if err == ERROR_FILE_NOT_FOUND {
        PlatformError::NotFound(text)
    } else {
        PlatformError::System(text)
    }
}
