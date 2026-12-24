//! 崩溃记录与"上次异常退出"检测（方案 4.12）。
//!
//! panic 钩子把位置、线程、内容与 Backtrace 写到 `<logs>/panic-<时间>.log` 后以
//! 101 结束进程。"运行中"标记文件在启动时创建、正常退出时删除；panic 路径
//! `process::exit` 不走 Drop，标记遗留下来，下次启动检测到就知道上次是异常退出。
//!
//! 未处理 SEH 异常的捕获与 minidump 要直接调 Windows API，不在本模块，
//! 留给后续里程碑（见任务汇报）。

use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 安装 panic 钩子。程序启动后要尽早调用。
pub fn install_panic_hook(logs_dir: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| l.to_string())
            .unwrap_or_else(|| "<未知位置>".to_owned());
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<未命名线程>").to_owned();
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<不可识别的 panic 载荷>".to_owned());
        let backtrace = Backtrace::force_capture();

        eprintln!("[panic] {location}（线程 {thread_name}）：{payload}；详情见日志目录");

        let report = format!(
            "位置：{location}\n线程：{thread_name}\n内容：{payload}\n\nBacktrace:\n{backtrace}\n"
        );
        // 钩子里只做"尽力而为"的落盘：写不进去也不能再 panic
        let _ = fs::create_dir_all(&logs_dir);
        let stamp = utc_now_string();
        let _ = fs::write(logs_dir.join(format!("panic-{stamp}.log")), report);

        // 101 是 Rust 的 panic 退出码。直接结束进程，让"运行中"标记留在原地
        std::process::exit(101);
    }));
}

/// "运行中"标记：持有期间文件在日志目录里；正常放下（Drop）时删除。
pub struct RunMarker {
    path: PathBuf,
}

impl RunMarker {
    /// 创建标记文件。发现上次遗留的标记时写一条日志（托盘提示由后续里程碑做）。
    pub fn create(logs_dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(logs_dir)?;
        let path = logs_dir.join("running.mark");
        if path.exists() {
            eprintln!(
                "[启动] 检测到上次异常退出：运行中标记 {} 还在，详情见日志目录",
                path.display()
            );
        }
        fs::write(&path, std::process::id().to_string())?;
        Ok(Self { path })
    }
}

/// 启动时打开运行中标记。它只服务于"上次异常退出"的检测，写不进去就照常运行，
/// 只是少了这项检测。为一个辅助功能拒绝启动的话，用户看到的是双击之后什么都没发生。
pub fn open_run_marker(logs_dir: &Path) -> Option<RunMarker> {
    match RunMarker::create(logs_dir) {
        Ok(marker) => Some(marker),
        Err(error) => {
            eprintln!("[启动] 运行中标记写不进日志目录：{error}；本次不做异常退出检测");
            None
        }
    }
}

impl Drop for RunMarker {
    fn drop(&mut self) {
        // 删不掉也无妨：下次启动只会多一条"异常退出"的日志
        let _ = fs::remove_file(&self.path);
    }
}

/// 现在的 UTC 时间，`YYYYMMDD-HHMMSS` 形式，用于 panic 日志文件名。
pub fn utc_now_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_seconds(secs)
}

/// 把 Unix 秒换成 `YYYYMMDD-HHMMSS`。不引第三方时间库，用 civil-from-days 算法。
pub fn format_utc_seconds(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// 天数（自 1970-01-01）转公历日期。Howard Hinnant 的算法，不做表驱动。
fn civil_from_days(days: i64) -> (i64, u64, u64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::fs;
    use std::path::PathBuf;

    /// 测试专用的可写目录。`std::env::temp_dir()` 依赖 `TMP`/`TEMP` 环境变量，
    /// 在 Git Bash 发起的进程里它们是 POSIX 风格的 `/tmp`，会被解析到盘根的
    /// `<盘>:\tmp`——本机的那个目录不可写。所以先真刀真枪探测，不行就退到
    /// 测试可执行文件所在的 target 目录（一定可写）。
    pub(crate) fn writable_test_dir(name: &str) -> PathBuf {
        let leaf = format!("icondock-app-test-{}-{name}", std::process::id());
        let from_temp = std::env::temp_dir().join(&leaf);
        let from_exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
            .map(|dir| dir.join(&leaf));
        for candidate in [Some(from_temp), from_exe].into_iter().flatten() {
            if fs::create_dir_all(&candidate).is_ok() {
                let probe = candidate.join(".probe");
                if fs::write(&probe, b"probe").is_ok() {
                    let _ = fs::remove_file(&probe);
                    return candidate;
                }
            }
        }
        panic!("找不到可写的测试目录：temp_dir 与 exe 目录都不可写");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::test_support::writable_test_dir;

    #[test]
    fn formats_known_utc_moments() {
        assert_eq!(format_utc_seconds(0), "19700101-000000");
        // 2025-01-01 00:00:00 UTC
        assert_eq!(format_utc_seconds(1_735_689_600), "20250101-000000");
        // 2026-12-23 00:00:00 UTC
        assert_eq!(format_utc_seconds(1_797_984_000), "20261223-000000");
        // 同日 06:30:05
        assert_eq!(
            format_utc_seconds(1_797_984_000 + 23_405),
            "20261223-063005"
        );
    }

    #[test]
    fn run_marker_is_created_and_removed_on_drop() {
        let dir = writable_test_dir("marker");
        let marker = RunMarker::create(&dir).expect("创建标记");
        let path = dir.join("running.mark");
        assert!(path.exists(), "运行中标记应当存在");
        drop(marker);
        assert!(!path.exists(), "正常放下后标记应当被删除");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leftover_marker_from_a_previous_crash_is_replaced_quietly() {
        let dir = writable_test_dir("leftover");
        let path = dir.join("running.mark");
        // 模拟上次异常退出留下的标记
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "424242").unwrap();

        let marker = RunMarker::create(&dir).expect("发现遗留标记也能创建");
        assert!(path.exists());
        drop(marker);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 日志目录用不了时启动不能停：拿到的是空标记，而不是把错误往上抛
    #[test]
    fn 日志目录写不进去时不中止启动() {
        let dir = tempfile::tempdir().expect("建临时目录");
        // 拿一个文件的位置当"目录"，建目录必然失败，不需要特殊的权限设置
        let blocker = dir.path().join("blocker");
        fs::write(&blocker, b"").expect("造一个占位的文件");
        assert!(
            RunMarker::create(&blocker).is_err(),
            "前提：这个位置确实建不了目录"
        );
        assert!(open_run_marker(&blocker).is_none());
    }
}
