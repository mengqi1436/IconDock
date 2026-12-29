//! 电源与桌面会话动作：睡眠、休眠、关机、重启、注销、锁定、清空回收站。
//! 除锁定和清空回收站外，执行前要先给进程启用关机特权 `SeShutdownPrivilege`。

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

pub(crate) fn hibernate_available() -> bool {
    unsafe { IsPwrHibernateAllowed() != 0 }
}

/// 睡眠（`hibernate = false`）或休眠（`true`），不弹确认框。
pub(crate) fn suspend(hibernate: bool) -> PlatformResult<()> {
    enable_shutdown_privilege()?;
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

/// 关机 / 重启 / 注销。不传强制标志，允许其他应用阻止，确认框由系统自己弹。
pub(crate) fn exit_windows(flags: EXIT_WINDOWS_FLAGS) -> PlatformResult<()> {
    enable_shutdown_privilege()?;
    unsafe { ExitWindowsEx(flags, SHUTDOWN_REASON(0)) }
        .map_err(|e| PlatformError::System(format!("无法执行关机/重启/注销：{e}")))
}

pub(crate) fn lock_workstation() -> PlatformResult<()> {
    unsafe { LockWorkStation() }.map_err(|e| PlatformError::System(format!("无法锁定：{e}")))
}

/// 清空回收站，保留系统自带的确认框。
pub(crate) fn empty_recycle_bin() -> PlatformResult<()> {
    // 路径传 null 表示清空所有盘的回收站；标志传 0 表示保留系统确认框
    match unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), 0) } {
        Ok(()) => Ok(()),
        Err(e) => {
            // 回收站本来就是空的时系统会返回 E_UNEXPECTED，这本来就是要的结果，算成功
            if e.code().0 == 0x8000_FFFFu32 as i32 {
                Ok(())
            } else {
                Err(PlatformError::System(format!("无法清空回收站：{e}")))
            }
        }
    }
}

/// 给当前进程启用关机特权 `SeShutdownPrivilege`。
fn enable_shutdown_privilege() -> PlatformResult<()> {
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
        // 注意：被组策略收走特权时，AdjustTokenPrivileges 也会返回成功（只是内部错误码变成
        // ERROR_NOT_ALL_ASSIGNED）。这里不细查，直接放行，让后面的动作自己失败报错更准确
        Ok(())
    }
}
