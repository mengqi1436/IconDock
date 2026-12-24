//! IconDock 入口。
//!
//! 启动顺序：更新器分支（新版本以 `--apply-update` 启动时在这里处理完直接退出）
//! → 卸载清理分支（`--uninstall-cleanup`）→ 软件渲染器环境变量（必须先于一切
//! Slint 调用）→ 平台初始化 → 数据目录 → panic 钩子 → 单实例 → 运行中标记
//! （上次异常退出检测）→ [`app::run`] 常驻。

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
    // 更新器模式：新版本 exe 以 --apply-update 启动时没有界面，处理完五步替换
    // 直接退出。必须放在设置 Slint 环境变量之前（不进 Slint 路径）
    match update::ApplyArgs::parse(std::env::args().skip(1)) {
        Ok(Some(apply_args)) => {
            return ExitCode::from(update::run_apply_update(&apply_args));
        }
        Ok(None) => {}
        Err(message) => {
            eprintln!("[更新器] {message}");
            return ExitCode::from(update::EXIT_BAD_ARGS);
        }
    }

    // 卸载清理：卸载程序在删除文件之前以 --uninstall-cleanup 调用，没有界面，做完直接退出。
    // 同样要放在 Slint 路径之前
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--uninstall-cleanup")
    {
        return ExitCode::from(uninstall_cleanup());
    }

    // 必须在任何 Slint 调用之前设置：产品只用软件渲染器，不链接 OpenGL（方案 7.4）
    std::env::set_var("SLINT_BACKEND", "winit-software");
    // 进程级初始化：声明按显示器感知 DPI，之后拿到的坐标才都是物理像素
    icondock_platform::init();

    // 应用层全部走 Platform trait；这里是唯一构造真实实现的一处
    let platform: Arc<dyn Platform> = Arc::new(RealPlatform);
    let dirs = match platform.data_dirs() {
        Ok(dirs) => dirs,
        Err(error) => {
            startup_failure(&format!("拿不到数据目录：{error}"));
            return ExitCode::FAILURE;
        }
    };
    // 三个数据目录在这里一次建好。首次使用时它们都不存在，而各处写文件的地方只管写，
    // 不建目录的话布局在面板第一次隐藏之前都存不下来（方案 6.1）
    for dir in [&dirs.config, &dirs.local, &dirs.logs] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            startup_failure(&format!("建不了数据目录 {}：{error}", dir.display()));
            return ExitCode::FAILURE;
        }
    }

    crash::install_panic_hook(dirs.logs.clone());

    let requests = Arc::new(app::ShowRequest::new());

    // 单实例要在运行中标记之前做：第二个实例不该看到第一个实例的标记而误报"上次异常退出"，
    // 更不能在退出时把第一个实例的标记删掉。
    // 拿不到锁（已有实例）就直接退出；机制不可用时记一条日志照常运行。
    // guard 与 listener 都要活到程序退出，提前放下就失去了单实例约束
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

    // 运行中标记：正常退出时删除；panic 路径直接 exit(101) 留下标记，
    // 下次启动由 RunMarker::create 检测到并写"上次异常退出"的日志
    // 隐藏的顶层属主窗口：四个窗口都挂到它名下，任务栏不给按钮、Alt+Tab 也不列出。
    // 必须在界面库建出任何窗口之前建好（界面库的窗口创建时就带它）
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
            // 发布版没有控制台，不弹这个框的话用户只看到托盘图标没出现，毫无线索
            icondock_platform::show_error_box(
                "IconDock 无法运行",
                &format!("{error}\n\n日志目录：{}", dirs.logs.display()),
            );
            ExitCode::FAILURE
        }
    };
    // 正常退出：释放单实例与运行中标记（panic 钩子的 exit 不走这里，标记留在原地）
    drop(show_listener);
    drop(instance_guard);
    drop(run_marker);
    code
}

/// 启动早期的致命错误。发布版没有控制台，不弹框的话用户只看到双击之后什么都没发生
fn startup_failure(message: &str) {
    eprintln!("[启动] {message}");
    icondock_platform::show_error_box("IconDock 无法启动", message);
}

/// 卸载清理（方案 9.2）：取消开机自启；桌面图标是由本程序藏起来的时候恢复显示。
/// 退出码 0 全部成功，1 有一步失败。要在卸载程序删掉配置之前调用，因为要读设置。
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

/// 桌面图标是不是本程序藏的：设置里开着"隐藏桌面图标"，而且桌面图标现在确实藏着。
/// 读不到设置或者查不到现状时都不算：宁可留着，也不乱动用户的桌面。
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
        // 设置里没开、读不到设置、或者桌面图标本来就露着，都不是本程序藏的
        assert!(!hidden_by_us(Some(false), Ok(true)));
        assert!(!hidden_by_us(None, Ok(true)));
        assert!(!hidden_by_us(Some(true), Ok(false)));
        // 查不到现状时不去动桌面
        assert!(!hidden_by_us(
            Some(true),
            Err(PlatformError::NotFound("桌面".to_owned()))
        ));
    }
}
