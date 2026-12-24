use std::{env, path::PathBuf};

fn main() {
    slint_build::compile("ui/app.slint").unwrap();
    embed_icon();
}

/// 把程序图标（resources/IconDock.ico）编进 exe。资源管理器里显示的文件图标就是它，
/// 窗口的大图标也从它加载（平台层 set_window_big_icon）。窗口本身不占任务栏按钮
/// （平台层 set_tool_window），标题栏用的小图标由各 .slint 窗口的 icon 属性（ui/icon.png）提供。
///
/// 用 Windows SDK 自带的资源编译器 rc.exe，由 cc 按机器上装好的 SDK 去找，不用另装东西。
/// 没有找到编译器时跳过：exe 退回系统默认图标，其余功能照常。
#[cfg(windows)]
fn embed_icon() {
    println!("cargo:rerun-if-changed=resources/IconDock.rc");
    println!("cargo:rerun-if-changed=resources/IconDock.ico");
    let target = env::var("TARGET").expect("构建脚本应当拿到 TARGET");
    let Some(rc) = cc::windows_registry::find_tool(&target, "rc.exe") else {
        eprintln!("[资源] 没找到资源编译器 rc.exe，exe 将不带程序图标");
        return;
    };
    let out =
        PathBuf::from(env::var("OUT_DIR").expect("构建脚本应当拿到 OUT_DIR")).join("IconDock.res");
    // 在资源目录里跑：脚本里引用的图标文件按相对路径找
    let status = rc
        .to_command()
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("IconDock.rc")
        .current_dir("resources")
        .status();
    match status {
        Ok(status) if status.success() => {}
        other => panic!("程序图标的资源编译失败：{other:?}"),
    }
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

#[cfg(not(windows))]
fn embed_icon() {}
