//! 开机自启：读写当前用户注册表 `Run` 键下的 `IconDock` 值（带引号的 exe 路径）。
//! 判断有没有开自启只看这个值在不在，不比路径。

use crate::launch::current_exe_path;
use crate::registry;
use icondock_core::platform::{PlatformError, PlatformResult};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "IconDock";

/// 现在有没有开机自启。值存在就是 true，不比较内容。
pub(crate) fn autostart_enabled() -> PlatformResult<bool> {
    let hkey = match registry::open_key(RUN_KEY, windows::Win32::System::Registry::KEY_READ) {
        Ok(hkey) => hkey,
        // Run 键本身不存在时视为没有自启（键首次写入时才创建）
        Err(PlatformError::NotFound(_)) => return Ok(false),
        Err(e) => return Err(e),
    };
    let value = registry::read_string(hkey, VALUE_NAME);
    registry::close_key(hkey);
    Ok(value.is_some())
}

/// 设置或取消开机自启。
pub(crate) fn set_autostart_enabled(enabled: bool) -> PlatformResult<()> {
    if enabled {
        let exe = current_exe_path()?;
        // 路径带引号：Program Files 这类带空格的目录不加引号会被截断
        let quoted = format!("\"{}\"", exe.display());
        let hkey = registry::create_key(RUN_KEY, windows::Win32::System::Registry::KEY_SET_VALUE)?;
        let result = registry::write_string(hkey, VALUE_NAME, &quoted);
        registry::close_key(hkey);
        result
    } else {
        // 本来就没开自启时直接返回：用写权限打开自启动键会被一些安全软件拦截报毒
        if !autostart_enabled()? {
            return Ok(());
        }
        let hkey = registry::open_key(RUN_KEY, windows::Win32::System::Registry::KEY_SET_VALUE)?;
        let name = windows::core::HSTRING::from(VALUE_NAME);
        let err = unsafe { windows::Win32::System::Registry::RegDeleteValueW(hkey, &name) };
        registry::close_key(hkey);
        // 值本来就不在也算取消成功，免得状态对不上时卡死
        if err == windows::Win32::Foundation::ERROR_SUCCESS
            || err == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND
        {
            Ok(())
        } else {
            Err(registry::reg_error("删除注册表值", err, VALUE_NAME))
        }
    }
}
