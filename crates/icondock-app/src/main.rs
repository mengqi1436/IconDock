//! IconDock 入口。
//!
//! 启动顺序：更新器分支（新版本以 `--apply-update` 启动时在这里处理完直接退出）
//! → 软件渲染器环境变量（必须先于一切 Slint 调用）→ 平台初始化 → 数据目录
//! → panic 钩子 → 单实例 → 运行中标记（上次异常退出检测）→ [`app::run`] 常驻。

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

use icondock_core::platform::Platform;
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

    // 必须在任何 Slint 调用之前设置：产品只用软件渲染器，不链接 OpenGL（方案 7.4）
    std::env::set_var("SLINT_BACKEND", "winit-software");
    // 进程级初始化：声明按显示器感知 DPI，之后拿到的坐标才都是物理像素
    icondock_platform::init();

    // 集成时把假实现换成 RealPlatform：应用层全部走 Platform trait，
    // 不碰 FakePlatform 的专有方法（这里是唯一允许构造它的一处）
    let platform: Arc<dyn Platform> = Arc::new(RealPlatform);
    let dirs = match platform.data_dirs() {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("[启动] 拿不到数据目录：{error}");
            return ExitCode::FAILURE;
        }
    };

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
    let run_marker = match crash::RunMarker::create(&dirs.logs) {
        Ok(marker) => marker,
        Err(error) => {
            eprintln!("[启动] 运行中标记写不进日志目录：{error}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("[启动] IconDock 运行中（pid {}）", std::process::id());

    let result = app::run(Arc::clone(&platform), Arc::clone(&requests));
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[退出] 运行出错：{error}");
            ExitCode::FAILURE
        }
    };
    // 正常退出：释放单实例与运行中标记（panic 钩子的 exit 不走这里，标记留在原地）
    drop(show_listener);
    drop(instance_guard);
    drop(run_marker);
    code
}
