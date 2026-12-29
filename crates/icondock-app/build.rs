use std::{env, path::PathBuf};

fn main() {
    slint_build::compile("ui/app.slint").unwrap();
    embed_icon();
}

/// 用系统资源编译器 rc.exe 把程序图标编进 exe（资源管理器文件图标和窗口大图标用它）。
/// 找不到 rc.exe 时跳过，exe 退回系统默认图标，不影响其它功能。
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
    // 切到 resources 目录跑：rc 脚本里的图标路径是相对路径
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
