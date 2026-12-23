//! 电源与桌面会话动作：睡眠、休眠、关机、重启、注销、锁定、清空回收站。
//!
//! 写法来自 W3 探针对 API 签名的静态确认：睡眠/休眠用 `SetSuspendState`，
//! 关机/重启/注销用 `ExitWindowsEx`，锁定用 `LockWorkStation`。
//! 这些动作需要 `SeShutdownPrivilege`，先给自己启用（失败交给动作本身报错）。

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::{IsPwrHibernateAllowed, SetSuspendState};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EXIT_WINDOWS_FLAGS, SHUTDOWN_REASON,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;

use icondock_core::platform::{PlatformError, PlatformResult};

/// 这台机器能不能休眠。由"休眠"菜单项置灰使用。
pub(crate) fn hibernate_available() -> bool {
    // 安全性：IsPwrHibernateAllowed 无参数无副作用
    unsafe { IsPwrHibernateAllowed() != 0 }
}

/// 睡眠（`hibernate = false`）或休眠（`true`）。不弹确认，确认是界面层的事。
pub(crate) fn suspend(hibernate: bool) -> PlatformResult<()> {
    // 方案 4.6：睡眠也需要关机特权
    enable_shutdown_privilege()?;
    // 安全性：SetSuspendState 只有三个标量参数
    let ok = unsafe { SetSuspendState(hibernate as u8, 0, 0) };
    if ok == 0 {
        return Err(PlatformError::System(if hibernate {
            "进入休眠失败：系统拒绝了休眠请求".to_owned()
        } else {
            "进入睡眠失败：系统拒绝了睡眠请求".to_owned()
        }));
    }
    Ok(())
}

/// 关机 / 重启 / 注销。`EWX_SHUTDOWN` / `EWX_REBOOT` 不带强制标志，应用可以阻止，
/// 系统自己弹确认（方案 4.6）。
pub(crate) fn exit_windows(flags: EXIT_WINDOWS_FLAGS) -> PlatformResult<()> {
    enable_shutdown_privilege()?;
    // 安全性：ExitWindowsEx 只有标量参数
    unsafe { ExitWindowsEx(flags, SHUTDOWN_REASON(0)) }
        .map_err(|e| PlatformError::System(format!("无法执行关机/重启/注销：{e}")))
}

/// 锁定当前会话。不需要关机特权。
pub(crate) fn lock_workstation() -> PlatformResult<()> {
    // 安全性：LockWorkStation 无参数
    unsafe { LockWorkStation() }.map_err(|e| PlatformError::System(format!("无法锁定：{e}")))
}

/// 清空回收站。保留系统自己的确认框（不传 `SHERB_NOCONFIRMATION`）。
pub(crate) fn empty_recycle_bin() -> PlatformResult<()> {
    // 安全性：root path 传 null 表示所有卷；SHEmptyRecycleBinW 只读参数
    match unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), 0) } {
        Ok(()) => Ok(()),
        Err(e) => {
            // 回收站本来就是空的时候系统返回 E_UNEXPECTED，结果已经是"空"，按成功处理
            if e.code().0 == 0x8000_FFFFu32 as i32 {
                Ok(())
            } else {
                Err(PlatformError::System(format!("无法清空回收站：{e}")))
            }
        }
    }
}

/// 给当前进程令牌启用 `SeShutdownPrivilege`。
///
/// 失败不提前拦截：`AdjustTokenPrivileges` 报"未指派"时说明本进程拿不到该特权
/// （组策略限制），让后面的动作自己失败并报错更准确。
fn enable_shutdown_privilege() -> PlatformResult<()> {
    // 安全性：token 由 OpenProcessToken 打开、出口 CloseHandle；luid 由系统填充
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(|e| PlatformError::System(format!("无法打开进程令牌：{e}")))?;

        let mut luid = windows::Win32::Foundation::LUID::default();
        let lookup = LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid);
        if let Err(e) = lookup {
            let _ = CloseHandle(token);
            return Err(PlatformError::System(format!("无法定位关机特权：{e}")));
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let result = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let _ = CloseHandle(token);
        if let Err(e) = result {
            return Err(PlatformError::System(format!("无法启用关机特权：{e}")));
        }
        // 注意：本进程没被指派该特权时（组策略限制），API 仍返回成功、只是
        // GetLastError 是 ERROR_NOT_ALL_ASSIGNED，这里没有区别，放行让后面的
        // 动作自己失败并报错
        Ok(())
    }
}
