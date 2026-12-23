use std::process::Command;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let exe = std::env::current_exe().expect("current_exe");
    let pid = std::process::id();

    // 失败路径用：长驻进程，占用自己这个 exe 文件不退出
    if args.iter().any(|a| a == "--longrun") {
        println!("LONGRUN-BEGIN PID={}", pid);
        println!("LONGRUN 占用中，30 秒后退出");
        std::thread::sleep(Duration::from_secs(30));
        println!("LONGRUN-END");
        return;
    }

    println!("OLD  v1.0 pid={} path={}", pid, exe.display());
    let dir = exe.parent().expect("parent").to_path_buf();
    let new_exe = dir.join("new.exe");
    // 按方案 9.3：旧进程以更新器模式启动新 exe，然后自己退出
    let r = Command::new(&new_exe)
        .arg("--apply-update")
        .arg(&exe)
        .arg("--wait-pid")
        .arg(pid.to_string())
        .arg("--new-exe")
        .arg(&new_exe)
        .arg("--timeout")
        .arg("5")
        .spawn();
    match r {
        Ok(c) => println!("OLD  启动更新器 ok new_pid={}", c.id()),
        Err(e) => println!("OLD  启动更新器失败: {}", e),
    }
    println!("OLD  退出");
}
