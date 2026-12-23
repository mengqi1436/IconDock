//! 开机自启：读写当前用户 `Run` 键下的注册表值。
//!
//! 实现对应方案 4.11：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下名为
//! `IconDock` 的 `REG_SZ`，值是带引号的 exe 完整路径。读取只看值是否存在，
//! 不比较路径——用户手动改过路径不影响"是否自启"的判断。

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
        // 值本来就不在时不必申请写权限。以写权限打开自启动键这个动作本身就会被一些
        // 安全软件拦截或报警（本机实测返回"拒绝访问"），从没开过自启的用户不该看到失败
        if !autostart_enabled()? {
            return Ok(());
        }
        let hkey = registry::open_key(RUN_KEY, windows::Win32::System::Registry::KEY_SET_VALUE)?;
        let name = windows::core::HSTRING::from(VALUE_NAME);
        // 安全性：RegDeleteValueW 只读参数
        let err = unsafe { windows::Win32::System::Registry::RegDeleteValueW(hkey, &name) };
        registry::close_key(hkey);
        // 值本来就不存在时也视为取消成功（幂等，方便状态不一致时自愈）
        if err == windows::Win32::Foundation::ERROR_SUCCESS
            || err == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND
        {
            Ok(())
        } else {
            Err(registry::reg_error("删除注册表值", err, VALUE_NAME))
        }
    }
}
