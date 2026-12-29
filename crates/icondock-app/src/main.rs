//! IconDock 入口。
//!
//! 启动顺序不能乱：卸载清理参数检查 → 设软件渲染器环境变量（必须先于一切 Slint 调用）
//! → 平台初始化 → 建数据目录 → panic 钩子 → 单实例检查 → 运行中标记 → [`app::run`] 常驻。

// 发布版不带控制台窗口；调试版保留，方便看运行日志
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod crash;
mod edge_zone;
mod geometry;
mod hotkey;
mod panel;
mod tray;
mod update;

slint::include_modules!();

use std::process::ExitCode;
use std::sync::Arc;

use icondock_core::platform::{Platform, PlatformResult};
use icondock_platform::RealPlatform;

fn main() -> ExitCode {
    // 卸载程序删文件前先带 --uninstall-cleanup 调我们做清理：不用界面，做完直接退出，必须赶在 Slint 初始化前
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--uninstall-cleanup")
    {
        return ExitCode::from(uninstall_cleanup());
    }

    // 只用软件渲染器：必须在任何 Slint 调用之前设好，Slint 初始化后再改就晚了
    std::env::set_var("SLINT_BACKEND", "winit-software");
    // 声明按显示器感知 DPI，之后拿到的窗口坐标才都是物理像素
    icondock_platform::init();

    let platform: Arc<dyn Platform> = Arc::new(RealPlatform);
    let dirs = match platform.data_dirs() {
        Ok(dirs) => dirs,
        Err(error) => {
            startup_failure(&format!("拿不到数据目录：{error}"));
            return ExitCode::FAILURE;
        }
    };
    // 提前建好三个数据目录：后面写配置和布局的地方只管写文件、不管建目录
    for dir in [&dirs.config, &dirs.local, &dirs.logs] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            startup_failure(&format!("建不了数据目录 {}：{error}", dir.display()));
            return ExitCode::FAILURE;
        }
    }

    crash::install_panic_hook(dirs.logs.clone());

    let requests = Arc::new(app::ShowRequest::new());

    // 单实例检查必须在运行中标记之前：否则第二个实例会把第一个实例的标记当成"上次崩溃残留"误报，
    // 退出时还会把正在运行的第一个实例的标记删掉。guard 和 listener 必须活到程序退出，提前释放就失去保护。
    let mut instance_guard = None;
    let mut show_listener = None;
    match icondock_platform::acquire_single_instance() {
        Ok(Some(guard)) => {
            instance_guard = Some(guard);
            let listener = {
                let requests = Arc::clone(&requests);
                icondock_platform::ShowRequestListener::new(Box::new(move || {
                    requests.request(app::ShowSource::SecondInstance);
                }))
            };
            match listener {
                Ok(listener) => {
                    show_listener = Some(listener);
                    eprintln!("[单实例] 已成为唯一实例，并开始监听显示请求");
                }
                Err(error) => {
                    eprintln!("[单实例] 显示请求监听建立失败：{error}；第二实例将无法唤出面板");
                }
            }
        }
        Ok(None) => {
            eprintln!("[单实例] 已有实例在运行，本次启动退出");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("[单实例] 机制不可用：{error}；照常运行");
        }
    }

    // 隐藏属主窗口必须在界面库创建任何窗口之前建好：窗口都挂它名下，任务栏和 Alt+Tab 才不露出来
    if !icondock_platform::install_default_owner() {
        eprintln!("[启动] 建不了隐藏属主窗口：任务栏与 Alt+Tab 可能露出本程序的窗口");
    }

    let run_marker = crash::open_run_marker(&dirs.logs);
    eprintln!("[启动] IconDock 运行中（pid {}）", std::process::id());

    let result = app::run(Arc::clone(&platform), Arc::clone(&requests));
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[退出] 运行出错：{error}");
            // 发布版没有控制台，不弹这个框用户只看到程序没起来，不知道发生了什么
            icondock_platform::show_error_box(
                "IconDock 无法运行",
                &format!("{error}\n\n日志目录：{}", dirs.logs.display()),
            );
            ExitCode::FAILURE
        }
    };
    // 正常退出时 drop 会删掉运行中标记并释放单实例锁；panic 钩子里的直接 exit 不走这里，标记才会留下
    drop(show_listener);
    drop(instance_guard);
    drop(run_marker);
    code
}

/// 启动早期致命错误弹窗（发布版没有控制台，不弹用户只看到双击没反应）。
fn startup_failure(message: &str) {
    eprintln!("[启动] {message}");
    icondock_platform::show_error_box("IconDock 无法启动", message);
}

/// 卸载清理：取消开机自启；桌面图标若是本程序藏的则恢复显示。退出码 0 全部成功，1 有失败。
/// 必须在卸载程序删掉配置之前调用，因为要读设置。
fn uninstall_cleanup() -> u8 {
    icondock_platform::init();
    let platform = RealPlatform;

    let mut failed = false;
    if let Err(error) = platform.set_autostart_enabled(false) {
        eprintln!("[卸载清理] 取消开机自启失败：{error}");
        failed = true;
    }

    let hiding = platform.data_dirs().ok().and_then(|dirs| {
        icondock_core::storage::load_settings(&dirs.config)
            .ok()
            .map(|outcome| outcome.into_value().hide_desktop_icons)
    });
    if hidden_by_us(hiding, platform.desktop_icons_hidden()) {
        if let Err(error) = platform.set_desktop_icons_hidden(false) {
            eprintln!("[卸载清理] 恢复桌面图标失败：{error}");
            failed = true;
        }
    }
    u8::from(failed)
}

/// 桌面图标是不是本程序藏的：设置里开了隐藏、且当前确实藏着才算。
/// 读不到设置或查不到现状一律不算：宁可留着，也不乱动用户的桌面。
fn hidden_by_us(setting: Option<bool>, currently_hidden: PlatformResult<bool>) -> bool {
    setting == Some(true) && currently_hidden == Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use icondock_core::platform::PlatformError;

    #[test]
    fn desktop_icons_are_ours_only_when_setting_and_desktop_agree() {
        assert!(hidden_by_us(Some(true), Ok(true)));
        assert!(!hidden_by_us(Some(false), Ok(true)));
        assert!(!hidden_by_us(None, Ok(true)));
        assert!(!hidden_by_us(Some(true), Ok(false)));
        assert!(!hidden_by_us(
            Some(true),
            Err(PlatformError::NotFound("桌面".to_owned()))
        ));
    }
}
