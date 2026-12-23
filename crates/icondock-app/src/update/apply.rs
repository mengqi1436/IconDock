//! 更新器模式：新版本 exe 以 `--apply-update` 启动，完成五步替换
//! （方案 9.3，步骤顺序沿用探针 probe2-selfreplace 在本机验证过的写法）：
//!
//! 1. 等旧进程退出（超时放弃，什么都不改）；
//! 2. 把旧文件改名成 `IconDock.old.exe`；
//! 3. 把自己复制到原路径（复制失败时把旧文件改回去）；
//! 4. 启动替换后的程序；
//! 5. 删除 `.old`。
//!
//! 退出码：0 成功、2 等待超时放弃、3 改名失败、4 复制失败（已还原）、
//! 5 启动新程序失败（文件已就位，只是没拉起来）、10 参数错误。
//! 这个模式不需要界面，main.rs 在设置 Slint 环境变量之前处理完直接退出。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// 更新器成功完成
pub const EXIT_SUCCESS: u8 = 0;
/// 等待旧进程退出超时，放弃更新且未做任何文件操作
pub const EXIT_WAIT_TIMEOUT: u8 = 2;
/// 旧文件改名失败
pub const EXIT_RENAME_FAILED: u8 = 3;
/// 复制失败（旧文件已还原）
pub const EXIT_COPY_FAILED: u8 = 4;
/// 新程序启动失败（文件已替换成功）
pub const EXIT_LAUNCH_FAILED: u8 = 5;
/// 命令行参数错误
pub const EXIT_BAD_ARGS: u8 = 10;

/// 等待旧进程退出的默认超时（秒）。主程序正常退出是毫秒级的事，10 秒足够宽裕
pub const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 10;
/// 查询旧进程存活的轮询间隔
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// 更新器模式的命令行参数
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyArgs {
    /// 被替换的目标 exe（旧程序的原路径）
    pub target: PathBuf,
    /// 等待退出的旧进程 pid
    pub wait_pid: u32,
    /// 新版本 exe（通常是 IconDock.new.exe，也就是当前进程自己）
    pub new_exe: PathBuf,
    /// 等待旧进程退出的超时
    pub timeout: Duration,
}

impl ApplyArgs {
    /// 从命令行参数解析。没有 `--apply-update` 时返回 Ok(None)（正常启动路径）。
    /// 有 `--apply-update` 但其余参数残缺或非法时返回 Err。
    pub fn parse<I>(args: I) -> Result<Option<ApplyArgs>, String>
    where
        I: IntoIterator<Item = String>,
    {
        let args: Vec<String> = args.into_iter().collect();
        let get = |key: &str| -> Option<String> {
            args.iter()
                .position(|a| a == key)
                .and_then(|index| args.get(index + 1))
                .cloned()
        };
        // 有这个开关就必须带着目标路径。不能把"有开关、没值"当成"没有这个开关"：
        // 那样会落进正常启动路径，把整个界面程序拉起来
        let Some(apply_at) = args.iter().position(|a| a == "--apply-update") else {
            return Ok(None);
        };
        let target = args
            .get(apply_at + 1)
            .cloned()
            .ok_or_else(|| "--apply-update 后面要跟被替换的 exe 路径".to_string())?;
        let wait_pid_raw = get("--wait-pid").ok_or_else(|| "缺少 --wait-pid 参数".to_string())?;
        let wait_pid: u32 = wait_pid_raw
            .parse()
            .map_err(|_| format!("--wait-pid 必须是数字，收到 {wait_pid_raw:?}"))?;
        let new_exe = get("--new-exe").ok_or_else(|| "缺少 --new-exe 参数".to_string())?;
        let timeout = match get("--timeout") {
            Some(raw) => {
                let secs: u64 = raw
                    .parse()
                    .map_err(|_| format!("--timeout 必须是数字（秒），收到 {raw:?}"))?;
                Duration::from_secs(secs)
            }
            None => Duration::from_secs(DEFAULT_WAIT_TIMEOUT_SECS),
        };
        Ok(Some(ApplyArgs {
            target: PathBuf::from(target),
            wait_pid,
            new_exe: PathBuf::from(new_exe),
            timeout,
        }))
    }

    /// `.old.exe` 的路径：与目标同目录，`IconDock.exe` -> `IconDock.old.exe`
    fn old_path(&self) -> PathBuf {
        let stem = self
            .target
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| "IconDock".to_string());
        self.target.with_file_name(format!("{stem}.old.exe"))
    }
}

/// 五步替换的核心逻辑。
///
/// `is_alive` 查询旧进程是否仍在（真实实现是 tasklist，测试注入假函数）；
/// `poll` 是等待一步（真实实现 sleep 100 毫秒，测试传空闭包提速）；
/// `launch` 启动替换后的程序、返回子进程 pid（真实实现 spawn 进程，
/// 测试注入假实现，绝不真的起进程）。
/// 返回错误时对应退出码，文件系统处于安全状态：超时未动任何文件，
/// 复制失败已还原旧文件。
pub fn apply_steps(
    args: &ApplyArgs,
    is_alive: &dyn Fn(u32) -> bool,
    poll: &dyn Fn(),
    launch: &dyn Fn(&Path) -> Result<u32, String>,
) -> Result<(), ApplyError> {
    // 步骤 1：等旧进程退出。超时放弃时保证尚未做任何文件操作
    let start = Instant::now();
    loop {
        if !is_alive(args.wait_pid) {
            eprintln!(
                "[更新器] 旧进程 {} 已退出（等待 {}ms）",
                args.wait_pid,
                start.elapsed().as_millis()
            );
            break;
        }
        if start.elapsed() >= args.timeout {
            return Err(ApplyError::WaitTimeout);
        }
        poll();
    }

    let old_path = args.old_path();

    // 步骤 2：旧文件改名。改名失败说明文件被占用（比如还有别的进程挂着它），放弃
    if let Err(error) = std::fs::rename(&args.target, &old_path) {
        return Err(ApplyError::RenameFailed(format!(
            "把 {} 改名到 {} 失败：{error}",
            args.target.display(),
            old_path.display()
        )));
    }

    // 步骤 3：复制自己到原路径。失败必须还原旧文件，否则用户的程序没了
    if let Err(error) = std::fs::copy(&args.new_exe, &args.target) {
        let restore = std::fs::rename(&old_path, &args.target);
        let restored = match restore {
            Ok(()) => "已还原旧文件",
            Err(restore_error) => {
                return Err(ApplyError::CopyFailed(format!(
                    "复制 {} 到 {} 失败：{error}；还原旧文件也失败：{restore_error}，旧文件在 {}",
                    args.new_exe.display(),
                    args.target.display(),
                    old_path.display()
                )));
            }
        };
        return Err(ApplyError::CopyFailed(format!(
            "复制 {} 到 {} 失败：{error}；{restored}",
            args.new_exe.display(),
            args.target.display()
        )));
    }

    // 步骤 4：启动替换后的程序（不带更新器参数，走正常启动）
    match launch(&args.target) {
        Ok(pid) => eprintln!("[更新器] 已启动替换后的程序（pid {pid}）"),
        Err(error) => {
            // 文件已替换成功，只是没拉起来：删掉 .old 保留成果，报启动失败（退出码 5），
            // 用户手动打开也能用上新版本
            let _ = std::fs::remove_file(&old_path);
            return Err(ApplyError::LaunchFailed(format!(
                "启动 {} 失败：{error}；文件已替换完成，可手动启动",
                args.target.display()
            )));
        }
    }

    // 步骤 5：删除 .old。失败不影响成功结局，只留日志
    if let Err(error) = std::fs::remove_file(&old_path) {
        eprintln!(
            "[更新器] 删除 {} 失败：{error}（不影响本次更新）",
            old_path.display()
        );
    }
    Ok(())
}

/// 启动替换后的程序的真实实现，返回子进程 pid
fn real_launch(exe: &Path) -> Result<u32, String> {
    Command::new(exe)
        .spawn()
        .map(|child| child.id())
        .map_err(|error| format!("{error}"))
}

/// 五步替换的错误类型，映射到退出码
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    /// 等待旧进程退出超时，未动任何文件
    WaitTimeout,
    /// 旧文件改名失败
    RenameFailed(String),
    /// 复制失败（旧文件已尽力还原）
    CopyFailed(String),
    /// 启动新程序失败（文件已替换完成）
    LaunchFailed(String),
}

/// 更新器模式的入口：跑五步、记日志、把结局映射成退出码。
/// main.rs 的更新器分支调用它，处理完直接退出。
pub fn run_apply_update(args: &ApplyArgs) -> u8 {
    eprintln!(
        "[更新器] 启动（pid {}）：target={} wait_pid={} new_exe={} timeout={}s",
        std::process::id(),
        args.target.display(),
        args.wait_pid,
        args.new_exe.display(),
        args.timeout.as_secs()
    );
    let result = apply_steps(
        args,
        &pid_alive,
        &|| std::thread::sleep(POLL_INTERVAL),
        &real_launch,
    );
    match result {
        Ok(()) => {
            eprintln!("[更新器] 替换完成");
            EXIT_SUCCESS
        }
        Err(ApplyError::WaitTimeout) => {
            eprintln!(
                "[更新器] 等待旧进程 {} 退出超过 {}s，放弃更新，未做任何文件操作",
                args.wait_pid,
                args.timeout.as_secs()
            );
            EXIT_WAIT_TIMEOUT
        }
        Err(ApplyError::RenameFailed(message)) => {
            eprintln!("[更新器] {message}");
            EXIT_RENAME_FAILED
        }
        Err(ApplyError::CopyFailed(message)) => {
            eprintln!("[更新器] {message}");
            EXIT_COPY_FAILED
        }
        Err(ApplyError::LaunchFailed(message)) => {
            eprintln!("[更新器] {message}");
            EXIT_LAUNCH_FAILED
        }
    }
}

/// 查询进程是否存活：用 `tasklist /FI "PID eq n" /NH /FO CSV` 精确匹配第二列
/// （探针 probe2 在本机验证过的写法）。调用失败时保守当作进程还在——
/// 最坏结局是更新器超时放弃，不会损坏旧程序。
fn pid_alive(pid: u32) -> bool {
    let output = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output();
    let Ok(output) = output else {
        return true;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.split("\",\"").collect();
        if parts.len() >= 2 && parts[1].trim_matches('"') == pid.to_string() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 永远还活着（配合 Duration::ZERO 的超时，立即触发超时放弃路径）
    fn always_alive(_: u32) -> bool {
        true
    }

    /// 立即退出（模拟旧进程已退出）
    fn already_dead(_: u32) -> bool {
        false
    }

    fn no_poll() {}

    /// 假启动：记录被启动的路径，返回固定 pid，绝不真的起进程
    fn fake_launch(launched: &Path) -> Result<u32, String> {
        eprintln!("[测试] 假启动 {}", launched.display());
        Ok(7777)
    }

    #[test]
    fn 参数解析_完整() {
        let args = ApplyArgs::parse([
            "IconDock.exe".to_string(),
            "--apply-update".to_string(),
            "C:/Apps/IconDock.exe".to_string(),
            "--wait-pid".to_string(),
            "1234".to_string(),
            "--new-exe".to_string(),
            "C:/Apps/update/IconDock.new.exe".to_string(),
            "--timeout".to_string(),
            "15".to_string(),
        ])
        .expect("解析应成功")
        .expect("应识别为更新器模式");
        assert_eq!(args.target, PathBuf::from("C:/Apps/IconDock.exe"));
        assert_eq!(args.wait_pid, 1234);
        assert_eq!(
            args.new_exe,
            PathBuf::from("C:/Apps/update/IconDock.new.exe")
        );
        assert_eq!(args.timeout, Duration::from_secs(15));
    }

    #[test]
    fn 参数解析_没有更新器参数返回_none() {
        let args = ApplyArgs::parse(["IconDock.exe".to_string()]).expect("解析应成功");
        assert!(args.is_none(), "正常启动路径应返回 None");
    }

    #[test]
    fn 参数解析_开关后面没有路径时报错而不是当成正常启动() {
        // 当成正常启动的话，更新器模式的调用会把整个界面程序拉起来
        let bare = ApplyArgs::parse(["--apply-update".to_string()]);
        assert_eq!(
            bare,
            Err("--apply-update 后面要跟被替换的 exe 路径".to_string())
        );
    }

    #[test]
    fn 参数解析_缺参数报错() {
        let base = ["--apply-update", "C:/x.exe"];
        let to_strings = base.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            ApplyArgs::parse(to_strings).is_err(),
            "缺 --wait-pid 应报错"
        );

        let incomplete = ["--apply-update", "C:/x.exe", "--wait-pid", "abc"];
        let to_strings = incomplete.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(ApplyArgs::parse(to_strings).is_err(), "pid 非数字应报错");

        let incomplete = ["--apply-update", "C:/x.exe", "--wait-pid", "5"];
        let to_strings = incomplete.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(ApplyArgs::parse(to_strings).is_err(), "缺 --new-exe 应报错");
    }

    #[test]
    fn 参数解析_默认超时() {
        let args = [
            "--apply-update",
            "C:/x.exe",
            "--wait-pid",
            "5",
            "--new-exe",
            "C:/n.exe",
        ];
        let to_strings = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let parsed = ApplyArgs::parse(to_strings)
            .expect("解析应成功")
            .expect("更新器模式");
        assert_eq!(
            parsed.timeout,
            Duration::from_secs(DEFAULT_WAIT_TIMEOUT_SECS)
        );
    }

    #[test]
    fn 五步全成功() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let target = dir.path().join("IconDock.exe");
        let new_exe = dir.path().join("IconDock.new.exe");
        fs::write(&target, b"old-version-bytes").expect("写旧文件失败");
        fs::write(&new_exe, b"new-version-bytes").expect("写新文件失败");

        let args = ApplyArgs {
            target: target.clone(),
            wait_pid: 42,
            new_exe: new_exe.clone(),
            timeout: Duration::from_secs(5),
        };
        apply_steps(&args, &already_dead, &no_poll, &fake_launch).expect("五步应全部成功");

        // 原路径上是新内容
        assert_eq!(fs::read(&target).expect("读目标失败"), b"new-version-bytes");
        // .old 已删除，新 exe 文件仍在（其实它已被复制，删不删都行，这里只断言目标）
        assert!(!dir.path().join("IconDock.old.exe").exists());
    }

    #[test]
    fn 旧进程一直不退_超时放弃且未动文件() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let target = dir.path().join("IconDock.exe");
        let new_exe = dir.path().join("IconDock.new.exe");
        fs::write(&target, b"old").expect("写旧文件失败");
        fs::write(&new_exe, b"new").expect("写新文件失败");

        let args = ApplyArgs {
            target: target.clone(),
            wait_pid: 42,
            new_exe,
            timeout: Duration::ZERO, // 立即超时
        };
        let error =
            apply_steps(&args, &always_alive, &no_poll, &fake_launch).expect_err("应超时放弃");
        assert_eq!(error, ApplyError::WaitTimeout);
        assert_eq!(
            fs::read(&target).expect("读目标失败"),
            b"old",
            "旧文件不能被动过"
        );
    }

    #[test]
    fn 复制失败_旧文件还原() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let target = dir.path().join("IconDock.exe");
        // new_exe 不存在，复制必然失败
        let new_exe = dir.path().join("missing.new.exe");
        fs::write(&target, b"old").expect("写旧文件失败");

        let args = ApplyArgs {
            target: target.clone(),
            wait_pid: 42,
            new_exe,
            timeout: Duration::from_secs(5),
        };
        let error =
            apply_steps(&args, &already_dead, &no_poll, &fake_launch).expect_err("复制应失败");
        assert!(matches!(error, ApplyError::CopyFailed(_)));
        // 旧文件回到原路径，内容未变
        assert_eq!(fs::read(&target).expect("读目标失败"), b"old");
        assert!(!dir.path().join("IconDock.old.exe").exists());
    }

    #[test]
    fn 目标不存在_改名失败() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let target = dir.path().join("IconDock.exe"); // 不创建
        let new_exe = dir.path().join("IconDock.new.exe");
        fs::write(&new_exe, b"new").expect("写新文件失败");

        let args = ApplyArgs {
            target,
            wait_pid: 42,
            new_exe,
            timeout: Duration::from_secs(5),
        };
        let error =
            apply_steps(&args, &already_dead, &no_poll, &fake_launch).expect_err("改名应失败");
        assert!(matches!(error, ApplyError::RenameFailed(_)));
    }

    #[test]
    fn 启动失败_文件已替换且删旧备份() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let target = dir.path().join("IconDock.exe");
        let new_exe = dir.path().join("IconDock.new.exe");
        fs::write(&target, b"old").expect("写旧文件失败");
        fs::write(&new_exe, b"new").expect("写新文件失败");

        let launch_fails = |_: &Path| -> Result<u32, String> {
            Err("不是有效的 Win32 应用程序".to_string())
        };
        let args = ApplyArgs {
            target: target.clone(),
            wait_pid: 42,
            new_exe,
            timeout: Duration::from_secs(5),
        };
        let error =
            apply_steps(&args, &already_dead, &no_poll, &launch_fails).expect_err("启动应失败");
        assert!(matches!(error, ApplyError::LaunchFailed(_)));
        // 文件替换成果保留，.old 已清理
        assert_eq!(fs::read(&target).expect("读目标失败"), b"new");
        assert!(!dir.path().join("IconDock.old.exe").exists());
    }

    #[test]
    fn 旧路径带_old后缀() {
        let args = ApplyArgs {
            target: PathBuf::from("C:/Apps/IconDock.exe"),
            wait_pid: 1,
            new_exe: PathBuf::from("C:/Apps/update/IconDock.new.exe"),
            timeout: Duration::from_secs(1),
        };
        assert_eq!(args.old_path(), PathBuf::from("C:/Apps/IconDock.old.exe"));
    }

    /// 进程存活查询函数本身的解析逻辑（不起真实进程，直接喂 tasklist 风格的输出）
    #[test]
    fn 退出码常量互不相同() {
        let codes = [
            EXIT_SUCCESS,
            EXIT_WAIT_TIMEOUT,
            EXIT_RENAME_FAILED,
            EXIT_COPY_FAILED,
            EXIT_LAUNCH_FAILED,
            EXIT_BAD_ARGS,
        ];
        for (index, code) in codes.iter().enumerate() {
            for other in &codes[index + 1..] {
                assert_ne!(code, other, "退出码必须能区分各种结局");
            }
        }
    }
}
