use std::process::Command;
use std::time::{Duration, Instant};

// 用 tasklist 精确匹配 CSV 第二列（PID）判断进程是否存在
fn pid_alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {}", pid), "/NH", "/FO", "CSV"])
        .output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout);
            for line in s.lines() {
                let parts: Vec<&str> = line.split("\",\"").collect();
                if parts.len() >= 2 && parts[1].trim_matches('"') == pid.to_string() {
                    return true;
                }
            }
            false
        }
        Err(e) => {
            println!("NEW  tasklist 调用失败（{}），保守当作进程还在", e);
            true
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 替换完成后被启动的新进程：证明原路径上现在是新版本
    if args.iter().any(|a| a == "--replaced") {
        println!(
            "NEW  v2.0 已就位 pid={} path={}",
            std::process::id(),
            std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        );
        return;
    }

    let get = |k: &str| -> Option<String> {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let target = get("--apply-update").expect("需要 --apply-update");
    let wait_pid: u32 = get("--wait-pid")
        .expect("需要 --wait-pid")
        .parse()
        .expect("pid 必须是数字");
    let new_exe = get("--new-exe").expect("需要 --new-exe");
    let timeout: u64 = get("--timeout")
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);

    println!(
        "NEW  更新器启动 pid={} target={} wait_pid={} timeout={}s",
        std::process::id(),
        target,
        wait_pid,
        timeout
    );

    // 步骤 1：等旧进程退出（方案 9.3：等旧进程退出）
    let start = Instant::now();
    loop {
        if !pid_alive(wait_pid) {
            println!(
                "NEW  [1/5] 等待旧进程 {} 退出 ok（耗时 {:?}）",
                wait_pid,
                start.elapsed()
            );
            break;
        }
        if start.elapsed() >= Duration::from_secs(timeout) {
            println!(
                "NEW  [1/5] 等待旧进程 {} 退出超时（{}s），放弃更新，未做任何文件操作",
                wait_pid, timeout
            );
            println!("APPLY-ABORT-TIMEOUT");
            std::process::exit(2);
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let tp = std::path::PathBuf::from(&target);
    let stem = tp.file_stem().unwrap().to_string_lossy().to_string();
    // 方案 9.3：IconDock.exe -> IconDock.old.exe
    let old_path = tp.with_file_name(format!("{}.old.exe", stem));

    // 步骤 2：把旧文件改名成 *.old.exe
    let r = std::fs::rename(&tp, &old_path);
    println!(
        "NEW  [2/5] 改名 {} -> {} : {:?}",
        target,
        old_path.display(),
        r
    );
    if r.is_err() {
        println!("APPLY-FAIL-RENAME");
        std::process::exit(3);
    }

    // 步骤 3：自己复制到原路径（复制失败时还原旧文件）
    let r = std::fs::copy(&new_exe, &tp);
    println!(
        "NEW  [3/5] 复制 {} -> {} : {:?}",
        new_exe,
        target,
        r.as_ref().map(|n| format!("{}字节", n))
    );
    if r.is_err() {
        let back = std::fs::rename(&old_path, &tp);
        println!("NEW  [3/5] 复制失败，还原旧文件: {:?}", back);
        println!("APPLY-FAIL-COPY");
        std::process::exit(4);
    }

    // 步骤 4：启动替换后的新进程
    match Command::new(&tp).arg("--replaced").spawn() {
        Ok(c) => println!("NEW  [4/5] 启动替换后的进程 ok pid={}", c.id()),
        Err(e) => println!("NEW  [4/5] 启动失败: {}", e),
    }

    // 步骤 5：删除 .old
    let r = std::fs::remove_file(&old_path);
    println!("NEW  [5/5] 删除 {} : {:?}", old_path.display(), r);

    println!("APPLY-DONE");
}
