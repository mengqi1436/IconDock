//! 自动更新：定时拉取 `latest.json` 和 `latest.sig`，对原始字节验签通过后才解析；
//! 版本更新就后台下载安装包、校验 SHA-256，等面板隐藏时静默运行安装包并退出本进程，
//! 由安装器关闭旧实例、覆盖安装并启动新版。任一步失败都放弃本轮并发
//! [`UpdateEvent::Failed`]（附发布页链接）。用 [`spawn`] 启动后台检查线程。

mod b64;
mod client;
mod manifest;
mod public_key;
mod updater;
mod version;

pub use updater::RoundOutcome;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use client::UreqClient;
use updater::DefaultUpdateIo;

/// 更新清单地址：直接拉仓库 raw 文件，不走 GitHub API，不占接口配额
pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mengqi1436/IconDock/main/update/latest.json";
pub const SIGNATURE_URL: &str =
    "https://raw.githubusercontent.com/mengqi1436/IconDock/main/update/latest.sig";
/// 发布页兜底地址：清单拉不到时发给界面层提示用户手动下载
pub const RELEASE_PAGE: &str = "https://github.com/mengqi1436/IconDock/releases/latest";

pub const FIRST_DELAY: Duration = Duration::from_secs(60);
pub const CHECK_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// 更新事件回调，在后台线程触发；界面层要用 `invoke_from_event_loop` 转回主线程处理
pub type EventHandler = Box<dyn Fn(UpdateEvent) + Send>;

/// 查询面板当前是否隐藏；会被后台线程调用，实现里不能碰只能在主线程碰的东西
pub type PanelHiddenCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// 检查器发给界面层的事件
pub enum UpdateEvent {
    /// 清单验签通过且版本更新，正在后台下载
    Downloading { version: String },
    /// 有新版本但自动更新失败，界面层提示并给发布页链接
    Failed { release_page: String },
    /// 新版本已就位，即将静默运行安装包并退出
    Ready { version: String },
}

#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub manifest_url: String,
    pub signature_url: String,
    pub current_version: String,
    pub download_dir: PathBuf,
    pub first_delay: Duration,
    pub interval: Duration,
    pub auto_update: bool,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        // LOCALAPPDATA 拿不到时目录为空，下载失败会走 Failed 分支，不影响常驻；正常调用方会传 DataDirs 的目录
        let download_dir = std::env::var("LOCALAPPDATA")
            .map(|base| PathBuf::from(base).join("IconDock").join("update"))
            .unwrap_or_default();
        Self {
            manifest_url: MANIFEST_URL.to_string(),
            signature_url: SIGNATURE_URL.to_string(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            download_dir,
            first_delay: FIRST_DELAY,
            interval: CHECK_INTERVAL,
            auto_update: true,
        }
    }
}

/// 在后台线程启动常驻检查（设置关闭自动更新时直接返回，不启动线程逻辑）。
///
/// 新版本就绪时先发 [`UpdateEvent::Ready`] 再启动安装包。调用方收到 Ready 后必须让主线程
/// 尽快走正常流程退出事件循环（删运行中标记、释放单实例锁）；退得慢安装器会等，但直接强退进程会误报崩溃。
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
                match updater::run_once_with_embedded_key(
                    &config,
                    &mut make_io(&config, &panel_hidden),
                    &on_event,
                ) {
                    RoundOutcome::Restarting => {
                        // 这里绝不能直接结束整个进程：主线程还没走正常退出（删运行中标记、释放单实例锁），
                        // 新版启动会误报上次是崩溃。Ready 事件已经发给界面层，本后台线程到此结束即可。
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

    /// 守住更新 URL 指向仓库的 update 目录：发布流程依赖这两个地址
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
    fn 检查器用的是配置里的地址() {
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
