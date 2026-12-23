//! 启动目标与执行系统工具。
//!
//! 启动写法来自 A1 探针（`probe-launch`）的实测：快捷方式按 `.lnk` 文件本身交给
//! `ShellExecuteExW`，由系统解析，MSI 广告快捷方式也能启动；商店应用的 `lpFile`
//! 是 `shell:AppsFolder\包族名!应用ID`。

use std::path::PathBuf;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::com;
use crate::util::win32_error_message;
use icondock_core::model::Target;
use icondock_core::platform::{LaunchRequest, PlatformError, PlatformResult};

/// 启动一个目标。
///
/// 参数与工作目录只对快捷方式与文件两类生效（`lpParameters` / `lpDirectory`），
/// 其余类型忽略这两个字段。提权用 `runas` 动词，同样只支持快捷方式与文件。
pub(crate) fn launch(request: &LaunchRequest) -> PlatformResult<()> {
    let is_lnk = matches!(request.target, Target::Lnk { .. });
    let is_file = matches!(request.target, Target::File { .. });

    if request.run_as_admin && !(is_lnk || is_file) {
        // 商店应用与网址没有可提权的可执行目标，方案 4.7 明确不显示该菜单项
        return Err(PlatformError::Unsupported(
            "这类目标不支持以管理员身份运行".to_owned(),
        ));
    }

    let (file, params, working_dir) = match &request.target {
        // 快捷方式按 .lnk 文件本身启动，由系统解析目标
        Target::Lnk { path, .. } => (
            path.clone(),
            request.args.clone(),
            request.working_dir.clone(),
        ),
        Target::File { path, .. } => (
            path.clone(),
            request.args.clone(),
            request.working_dir.clone(),
        ),
        // 文件夹没有参数与工作目录
        Target::Folder { path, .. } => (path.clone(), None, None),
        Target::Appx { aumid, .. } => (format!("shell:AppsFolder\\{aumid}"), None, None),
        Target::Url { url, .. } => (url.clone(), None, None),
        // 系统工具走 run_system_tool，那里有特权与错误处理
        Target::System { .. } => {
            return Err(PlatformError::Unsupported(
                "系统工具请用执行系统工具的接口".to_owned(),
            ));
        }
    };

    com::with_com(|| {
        // HSTRING 要在 ShellExecuteExW 调用期间存活，先绑定再组装
        let file_h = HSTRING::from(&file);
        let verb_h = if request.run_as_admin {
            // runas：UAC 由系统弹出，普通权限的常驻进程绕不过去，这是方案 4.8 的规则
            Some(HSTRING::from("runas"))
        } else {
            None
        };
        let params_h = params.as_ref().map(HSTRING::from);
        let dir_h = working_dir.as_ref().map(|d| HSTRING::from(d.as_os_str()));

        // 安全性：SHELLEXECUTEINFOW 的指针字段全部指向上面仍存活的 HSTRING
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // FLAG_NO_UI：失败时不弹系统错误对话框，错误转成结果返回给界面层
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: match &verb_h {
                Some(v) => PCWSTR(v.as_ptr()),
                None => PCWSTR::null(),
            },
            lpFile: PCWSTR(file_h.as_ptr()),
            lpParameters: match &params_h {
                Some(p) => PCWSTR(p.as_ptr()),
                None => PCWSTR::null(),
            },
            lpDirectory: match &dir_h {
                Some(d) => PCWSTR(d.as_ptr()),
                None => PCWSTR::null(),
            },
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // 安全性：sei 的内存布局正确，系统只读它的字段
        if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
            // 失败后立刻取 GetLastError；1223（已取消）不区分原因——目标不存在
            // 与用户拒绝 UAC 返回同一个码，提示里写"无法启动"即可（方案 4.3）
            let code = unsafe { windows::Win32::Foundation::GetLastError() };
            return Err(PlatformError::System(format!(
                "无法启动 {}：{}",
                file,
                win32_error_message(code)
            )));
        }
        Ok(())
    })
}

/// 执行一项系统工具。具体动作在 [`crate::power`] 与本文件的两小类里：
/// 有 shell 解析名的走 `ShellExecuteExW`，电源与桌面会话动作走专用 API。
pub(crate) fn run_system_tool(tool: icondock_core::model::SystemTool) -> PlatformResult<()> {
    use icondock_core::model::SystemTool as Tool;

    match tool {
        // shell 类：与普通启动同一个调用路径，只是固定解析名
        Tool::ThisPc
        | Tool::RecycleBin
        | Tool::Settings
        | Tool::ControlPanel
        | Tool::TaskManager
        | Tool::Run
        | Tool::NetworkConnections
        | Tool::ShowDesktop => {
            let parsing = shell_parsing_name(tool);
            shell_execute(parsing, None)
        }
        // 桌面会话与电源动作走专用 API，见 power 模块
        Tool::Lock => crate::power::lock_workstation(),
        Tool::Sleep => crate::power::suspend(false),
        Tool::Hibernate => crate::power::suspend(true),
        Tool::Shutdown => {
            crate::power::exit_windows(windows::Win32::System::Shutdown::EWX_SHUTDOWN)
        }
        Tool::Reboot => crate::power::exit_windows(windows::Win32::System::Shutdown::EWX_REBOOT),
        Tool::Logoff => crate::power::exit_windows(windows::Win32::System::Shutdown::EWX_LOGOFF),
        Tool::EmptyRecycleBin => crate::power::empty_recycle_bin(),
    }
}

/// shell 类系统工具的解析名。来自方案 4.6 的表与 W3/A4 探针的解析验证。
fn shell_parsing_name(tool: icondock_core::model::SystemTool) -> &'static str {
    use icondock_core::model::SystemTool as Tool;
    match tool {
        Tool::ThisPc => "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        Tool::RecycleBin => "shell:::{645FF040-5081-101B-9F08-00AA002F954E}",
        Tool::Settings => "ms-settings:",
        Tool::ControlPanel => "shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}",
        Tool::TaskManager => "taskmgr.exe",
        Tool::Run => "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}",
        Tool::NetworkConnections => "shell:::{992CFFA0-F557-101A-88EC-00DD010CCC48}",
        Tool::ShowDesktop => "shell:::{3080F90D-D7AD-11D9-BD98-0000947B0257}",
        _ => unreachable!("shell 类系统工具之外的工具不应进入该函数"),
    }
}

/// 用 `ShellExecuteExW` 启动一个解析名。带 `FLAG_NO_UI`，失败转成结果错误。
fn shell_execute(file: &str, params: Option<&str>) -> PlatformResult<()> {
    let file_h = HSTRING::from(file);
    let params_h = params.map(HSTRING::from);
    // 安全性：指针字段指向上面仍存活的 HSTRING
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file_h.as_ptr()),
        lpParameters: match &params_h {
            Some(p) => PCWSTR(p.as_ptr()),
            None => PCWSTR::null(),
        },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // 安全性：sei 的内存布局正确，系统只读它的字段
    if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
        let code = unsafe { windows::Win32::Foundation::GetLastError() };
        return Err(PlatformError::System(format!(
            "无法执行系统工具：{}",
            win32_error_message(code)
        )));
    }
    Ok(())
}

/// 当前进程的可执行文件完整路径（开机自启要写进注册表）。
pub(crate) fn current_exe_path() -> PlatformResult<PathBuf> {
    std::env::current_exe().map_err(|e| PlatformError::System(format!("无法获取程序自身路径：{e}")))
}
