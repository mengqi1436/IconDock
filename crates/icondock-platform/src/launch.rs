//! 启动目标与执行系统工具。
//! 快捷方式直接把 `.lnk` 交给 `ShellExecuteExW` 解析（这样 MSI 广告快捷方式也能正常启动）；
//! 商店应用用 `shell:AppsFolder\包族名!应用ID` 启动。

use std::path::{Path, PathBuf};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::com;
use crate::util::win32_error_message;
use icondock_core::model::Target;
use icondock_core::platform::{LaunchRequest, PlatformError, PlatformResult};

/// 启动一个目标。参数与工作目录只对快捷方式和文件生效；只有这两类支持管理员提权。
pub(crate) fn launch(request: &LaunchRequest) -> PlatformResult<()> {
    let is_lnk = matches!(request.target, Target::Lnk { .. });
    let is_file = matches!(request.target, Target::File { .. });

    if request.run_as_admin && !(is_lnk || is_file) {
        return Err(PlatformError::Unsupported(
            "这类目标不支持以管理员身份运行".to_owned(),
        ));
    }

    // 系统工具统一走 run_system_tool
    if matches!(request.target, Target::System { .. }) {
        return Err(PlatformError::Unsupported(
            "系统工具请用执行系统工具的接口".to_owned(),
        ));
    }

    let (file, params, working_dir) = launch_source(
        &request.target,
        request.args.as_deref(),
        request.working_dir.as_deref(),
    );

    com::with_com(|| {
        // 传给系统的是裸指针，这些 HSTRING 在 ShellExecuteExW 返回前必须一直活着
        let file_h = HSTRING::from(&file);
        let verb_h = if request.run_as_admin {
            // runas 动词触发系统 UAC 弹窗，普通权限进程自己没法绕过去
            Some(HSTRING::from("runas"))
        } else {
            None
        };
        let params_h = params.as_ref().map(HSTRING::from);
        let dir_h = working_dir.as_ref().map(|d| HSTRING::from(d.as_os_str()));

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // 失败时不弹系统错误对话框，把错误交回界面层处理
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
        if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
            // 失败后马上读 GetLastError。1223（已取消）同时表示"用户拒绝了 UAC"和"目标不存在"，
            // 单靠这个码区分不了两者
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

/// 算出传给 `ShellExecuteExW` 的文件、参数和工作目录。
/// `.lnk` 还在就直接启动 `.lnk`；`.lnk` 被删了就回退到缓存的真实目标路径，
/// 参数与工作目录优先用用户设置，没有再退回快捷方式里存的值。
fn launch_source(
    target: &Target,
    args: Option<&str>,
    working_dir: Option<&Path>,
) -> (String, Option<String>, Option<PathBuf>) {
    match target {
        Target::Lnk { path, resolved, .. } => {
            let own_args = args.map(str::to_owned);
            let own_dir = working_dir.map(Path::to_path_buf);
            if Path::new(path).exists() {
                return (path.clone(), own_args, own_dir);
            }
            if let Some(saved) = resolved {
                if Path::new(&saved.path).exists() {
                    let params = own_args.or_else(|| saved.args.clone());
                    // 没指定工作目录就退到目标 exe 所在目录，否则程序会继承 IconDock 自己的工作目录
                    let dir = own_dir
                        .or_else(|| saved.working_dir.as_ref().map(PathBuf::from))
                        .or_else(|| Path::new(&saved.path).parent().map(Path::to_path_buf));
                    return (saved.path.clone(), params, dir);
                }
            }
            (path.clone(), own_args, own_dir)
        }
        Target::File { path, .. } => (
            path.clone(),
            args.map(str::to_owned),
            working_dir.map(Path::to_path_buf),
        ),
        // 文件夹没有参数与工作目录
        Target::Folder { path, .. } => (path.clone(), None, None),
        Target::Appx { aumid, .. } => (format!("shell:AppsFolder\\{aumid}"), None, None),
        Target::Url { url, .. } => (url.clone(), None, None),
        Target::System { .. } => unreachable!("系统工具不经 launch_source"),
    }
}

pub(crate) fn run_system_tool(tool: icondock_core::model::SystemTool) -> PlatformResult<()> {
    use icondock_core::model::SystemTool as Tool;

    match tool {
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

fn shell_execute(file: &str, params: Option<&str>) -> PlatformResult<()> {
    let file_h = HSTRING::from(file);
    let params_h = params.map(HSTRING::from);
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
    if unsafe { ShellExecuteExW(&mut sei) }.is_err() {
        let code = unsafe { windows::Win32::Foundation::GetLastError() };
        return Err(PlatformError::System(format!(
            "无法执行系统工具：{}",
            win32_error_message(code)
        )));
    }
    Ok(())
}

pub(crate) fn current_exe_path() -> PlatformResult<PathBuf> {
    std::env::current_exe().map_err(|e| PlatformError::System(format!("无法获取程序自身路径：{e}")))
}

#[cfg(test)]
mod tests {
    use super::launch_source;
    use icondock_core::model::{Display, ResolvedShortcut, Target};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("icondock-launch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn saved(path: &str, args: Option<&str>, working_dir: Option<&str>) -> ResolvedShortcut {
        ResolvedShortcut {
            path: path.to_owned(),
            args: args.map(str::to_owned),
            working_dir: working_dir.map(str::to_owned),
        }
    }

    #[test]
    fn existing_lnk_still_launches_by_shortcut_path() {
        let dir = temp_dir("existing");
        let lnk_path = dir.join("桌面.lnk");
        let exe = dir.join("app.exe");
        fs::write(&lnk_path, b"").unwrap();
        fs::write(&exe, b"").unwrap();
        let target = Target::Lnk {
            path: lnk_path.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(
                &exe.to_string_lossy(),
                Some("--saved"),
                Some(&dir.to_string_lossy()),
            )),
        };
        let (file, args, working_dir) = launch_source(&target, None, None);
        assert_eq!(file, lnk_path.to_string_lossy().to_string());
        assert_eq!(args, None, "快捷方式还在时由系统解析自带参数");
        assert_eq!(working_dir, None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_lnk_falls_back_to_saved_target_with_snapshot_args() {
        let dir = temp_dir("fallback");
        let exe = dir.join("app.exe");
        fs::write(&exe, b"").unwrap();
        let dead_lnk = dir.join("桌面.lnk");
        let target = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(
                &exe.to_string_lossy(),
                Some("--saved"),
                Some(&dir.to_string_lossy()),
            )),
        };
        let (file, args, working_dir) = launch_source(&target, None, None);
        assert_eq!(
            file,
            exe.to_string_lossy().to_string(),
            "回退到保存的绝对路径"
        );
        assert_eq!(args.as_deref(), Some("--saved"));
        assert_eq!(working_dir, Some(dir.clone()));

        // 显示设置优先于快照
        let other_dir = dir.join("other");
        let (_, args, working_dir) = launch_source(&target, Some("--display"), Some(&other_dir));
        assert_eq!(args.as_deref(), Some("--display"));
        assert_eq!(working_dir, Some(other_dir));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fallback_without_saved_working_dir_uses_target_directory() {
        let dir = temp_dir("workdir-default");
        let sub = dir.join("app");
        fs::create_dir_all(&sub).unwrap();
        let exe = sub.join("app.exe");
        fs::write(&exe, b"").unwrap();
        let dead_lnk = dir.join("桌面.lnk");
        let target = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(&exe.to_string_lossy(), None, None)),
        };
        let (file, args, working_dir) = launch_source(&target, None, None);
        assert_eq!(file, exe.to_string_lossy().to_string());
        assert_eq!(args, None);
        assert_eq!(
            working_dir,
            Some(sub.clone()),
            "没写工作目录时用目标所在目录"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_lnk_without_usable_snapshot_keeps_original_path() {
        let dir = temp_dir("unusable");
        let dead_lnk = dir.join("桌面.lnk");
        let missing_target = dir.join("gone.exe");
        let with_missing = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved(&missing_target.to_string_lossy(), Some("--x"), None)),
        };
        let (file, args, _) = launch_source(&with_missing, None, None);
        assert_eq!(
            file,
            dead_lnk.to_string_lossy().to_string(),
            "快照目标也不在时仍交给系统报错"
        );
        assert_eq!(args, None);

        let no_snapshot = Target::Lnk {
            path: dead_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: None,
        };
        let (file, _, _) = launch_source(&no_snapshot, None, None);
        assert_eq!(file, dead_lnk.to_string_lossy().to_string());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_target_kinds_are_unchanged() {
        let file = Target::File {
            path: "C:\\a.exe".to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            launch_source(&file, Some("--a"), Some(Path::new("C:\\work"))),
            (
                "C:\\a.exe".to_owned(),
                Some("--a".to_owned()),
                Some(PathBuf::from("C:\\work"))
            )
        );
        let folder = Target::Folder {
            path: "C:\\dir".to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            launch_source(&folder, Some("--a"), Some(Path::new("C:\\work"))),
            ("C:\\dir".to_owned(), None, None)
        );
        let appx = Target::Appx {
            aumid: "A.B!App".to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            launch_source(&appx, None, None),
            ("shell:AppsFolder\\A.B!App".to_owned(), None, None)
        );
        let url = Target::Url {
            url: "https://example.com".to_owned(),
            display: Display::default(),
        };
        assert_eq!(
            launch_source(&url, None, None),
            ("https://example.com".to_owned(), None, None)
        );
    }
}
