//! 自动更新模块（DESIGN.md 9.3 与 3.4）。
//!
//! 流程：每 15 分钟（首轮在启动 1 分钟后）拉取仓库 `update/latest.json` 与
//! `latest.sig`，对原始字节验签通过后才解析；版本更新才后台下载，SHA-256
//! 校验一致后，等面板处于隐藏状态时以更新器模式启动新 exe 并退出，替换工作
//! 由新 exe 完成（五步见 [`apply`]）。任何一步失败都放弃本轮并给界面层发
//! [`UpdateEvent::Failed`]（带发布页链接）。
//!
//! 对外接口：
//! - [`spawn`]：后台线程常驻检查（尊重设置的 auto_update 开关）；
//! - [`check_once`]：手动检查一次（托盘"检查更新"菜单用，不看 auto_update）；
//! - [`ApplyArgs::parse`] + [`run_apply_update`]：main.rs 最开头的更新器模式分支。

// 常驻检查（spawn/check_once）要由 app.rs 的编排层接线后才会被 bin 引用，
// 接线完成前整个模块在 bin 视角是"已实现未使用"。接线后应删除本行 allow。
#![allow(dead_code)]

mod apply;
mod b64;
mod client;
mod manifest;
mod public_key;
mod updater;
mod version;

pub use apply::{run_apply_update, ApplyArgs, EXIT_BAD_ARGS};
pub use updater::RoundOutcome;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use client::UreqClient;
use updater::DefaultUpdateIo;

/// 更新清单的检查地址：仓库 `update/latest.json` 的 raw 链接（方案 9.3：
/// 不走 GitHub API，不占 API 配额）
pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mengqi1436/IconDock/main/update/latest.json";
/// 签名文件的检查地址，与清单同目录
pub const SIGNATURE_URL: &str =
    "https://raw.githubusercontent.com/mengqi1436/IconDock/main/update/latest.sig";
/// 发布页地址：清单本身拿不到时（拉清单就失败）给界面层兜底用
pub const RELEASE_PAGE: &str = "https://github.com/mengqi1436/IconDock/releases/latest";

/// 启动后到首次检查的间隔（方案 9.3：启动后 1 分钟做第一次检查）
pub const FIRST_DELAY: Duration = Duration::from_secs(60);
/// 检查间隔（方案 9.3：之后每 15 分钟一次）
pub const CHECK_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// 更新事件的接收回调，在后台线程被调用；界面层用它转发回主线程
/// （`invoke_from_event_loop`）更新提示
pub type EventHandler = Box<dyn Fn(UpdateEvent) + Send>;

/// "面板现在是否隐藏"的查询。由主代理接主线程的面板状态
/// （窗口句柄比较等，须在事件循环线程外可安全调用）。
pub type PanelHiddenCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// 检查器发给界面层的事件（提示界面由后续里程碑实现）
pub enum UpdateEvent {
    /// 清单验签通过且版本更新，正在后台下载
    Downloading { version: String },
    /// 有新版本但自动更新失败，界面层提示并给发布页链接
    Failed { release_page: String },
    /// 新版本已就位，即将以更新器模式重启替换
    Ready { version: String },
}

/// 更新检查器的配置
#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub manifest_url: String,
    pub signature_url: String,
    /// 当前程序版本，与清单版本比较（一般取 `env!("CARGO_PKG_VERSION")`）
    pub current_version: String,
    /// 新版本下载目录（`%LOCALAPPDATA%\IconDock\update`）
    pub download_dir: PathBuf,
    /// 当前运行的 exe 路径（更新器的替换目标）
    pub target_exe: PathBuf,
    /// 首次检查前的延迟
    pub first_delay: Duration,
    /// 检查间隔
    pub interval: Duration,
    /// 更新器等待旧进程退出的超时（秒），透传给 `--apply-update`
    pub updater_timeout_secs: u64,
    /// 设置里的"自动更新"开关（`Settings::auto_update`）
    pub auto_update: bool,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        // LOCALAPPDATA 拿不到时下载目录为空，下载会失败并走 Failed 路径，
        // 不影响常驻；正常接线应由调用方用 DataDirs 的 update 目录覆盖
        let download_dir = std::env::var("LOCALAPPDATA")
            .map(|base| PathBuf::from(base).join("IconDock").join("update"))
            .unwrap_or_default();
        let target_exe = std::env::current_exe().unwrap_or_default();
        Self {
            manifest_url: MANIFEST_URL.to_string(),
            signature_url: SIGNATURE_URL.to_string(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            download_dir,
            target_exe,
            first_delay: FIRST_DELAY,
            interval: CHECK_INTERVAL,
            updater_timeout_secs: apply::DEFAULT_WAIT_TIMEOUT_SECS,
            auto_update: true,
        }
    }
}

/// 启动后台常驻检查器，返回线程句柄（一般直接丢弃，进程退出时线程自然消失）。
///
/// `on_event` 在这个后台线程上被调用；`panel_hidden` 由主代理接主线程的面板状态。
/// 设置里关闭了自动更新时，本函数直接返回、不启动任何东西。
///
/// 新版本就绪时先发 [`UpdateEvent::Ready`]，然后启动更新器并结束本线程。更新器只等
/// `updater_timeout_secs` 这么久，所以调用方收到 Ready 之后必须让主线程在这个时间内
/// 有序退出，否则更新器放弃、本轮更新落空（文件不会动）。
pub fn spawn(
    config: UpdateConfig,
    on_event: EventHandler,
    panel_hidden: PanelHiddenCheck,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("update-check".to_string())
        .spawn(move || {
            if !config.auto_update {
                eprintln!("[更新] 自动更新已在设置中关闭，检查器不启动");
                return;
            }
            eprintln!(
                "[更新] 检查器启动：{}s 后首次检查，之后每 {}s 一次",
                config.first_delay.as_secs(),
                config.interval.as_secs()
            );
            std::thread::sleep(config.first_delay);
            loop {
                // Ready 事件由 run_once 在启动更新器前发出（它手上才有新版本号）
                match updater::run_once_with_embedded_key(
                    &config,
                    &mut make_io(&config, &panel_hidden),
                    &on_event,
                ) {
                    RoundOutcome::Restarting => {
                        // 更新器已经在等旧进程退出。这里不能 exit：那样主线程来不及做
                        // 有序退出（删运行中标记、释放单实例锁），新进程会误报"上次异常退出"。
                        // Ready 事件已交给界面层，由主线程退出事件循环让位，线程到这里结束
                        return;
                    }
                    RoundOutcome::Failed => eprintln!("[更新] 本轮失败，下一轮再试"),
                    RoundOutcome::Postponed => eprintln!("[更新] 本轮推迟，下一轮再试"),
                    RoundOutcome::UpToDate => eprintln!("[更新] 已是最新版本"),
                }
                std::thread::sleep(config.interval);
            }
        })
        .expect("更新检查线程创建失败")
}

/// 手动检查一次（托盘"检查更新"菜单）。同步执行一轮，适合放进临时线程跑；
/// 与 [`spawn`] 不同，它不看 auto_update 开关——用户主动点"检查更新"
/// 属于明确意图。
pub fn check_once(
    config: &UpdateConfig,
    on_event: &EventHandler,
    panel_hidden: PanelHiddenCheck,
) -> RoundOutcome {
    updater::run_once_with_embedded_key(config, &mut make_io(config, &panel_hidden), on_event)
}

fn make_io(config: &UpdateConfig, panel_hidden: &PanelHiddenCheck) -> DefaultUpdateIo {
    let client: Arc<dyn client::HttpClient> = Arc::new(UreqClient::new());
    DefaultUpdateIo::new(
        client,
        config.manifest_url.clone(),
        config.signature_url.clone(),
        Arc::clone(panel_hidden),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 占位公钥格式由 public_key.rs 自己的测试守住；
    /// 这里守住常量 URL 指向仓库的 update 目录（发布流程依赖这两个地址）
    #[test]
    fn 检查地址指向仓库_update_目录() {
        assert!(MANIFEST_URL.ends_with("/update/latest.json"));
        assert!(SIGNATURE_URL.ends_with("/update/latest.sig"));
        assert!(MANIFEST_URL.starts_with("https://raw.githubusercontent.com/"));
        assert!(RELEASE_PAGE.starts_with("https://github.com/"));
    }

    #[test]
    fn 默认配置合理() {
        let config = UpdateConfig::default();
        assert!(config.auto_update, "自动更新默认开");
        assert_eq!(config.first_delay, Duration::from_secs(60));
        assert_eq!(config.interval, Duration::from_secs(900));
        assert_eq!(config.current_version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn apply_参数解析转发正常路径() {
        let none = ApplyArgs::parse(["IconDock.exe".to_string()]);
        assert!(none.is_ok() && none.unwrap().is_none());
    }

    #[test]
    fn 检查器用的是配置里的地址() {
        // 配置里改了地址（测试用的假服务器、将来的镜像）必须真的生效
        let config = UpdateConfig {
            manifest_url: "https://example.invalid/latest.json".to_string(),
            signature_url: "https://example.invalid/latest.sig".to_string(),
            ..UpdateConfig::default()
        };
        let panel_hidden: PanelHiddenCheck = Arc::new(|| true);
        let io = make_io(&config, &panel_hidden);
        assert_eq!(
            io.sources(),
            (
                "https://example.invalid/latest.json",
                "https://example.invalid/latest.sig"
            )
        );
    }
}
