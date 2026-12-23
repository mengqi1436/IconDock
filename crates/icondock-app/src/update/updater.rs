//! 把"拉清单 → 验签 → 解析 → 比版本 → 下载 → 校验 → 重启替换"编排成一轮检查
//! （方案 9.3 的流程图）。网络与文件操作全部收在 [`UpdateIo`] trait 后面，
//! 用假实现即可测试整条流程，不联网、不启动真实进程。

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::update::client::{
    with_retry, HttpClient, HttpError, RetryPolicy, DOWNLOAD_MAX_BYTES, MANIFEST_MAX_BYTES,
};
use crate::update::manifest;
use crate::update::public_key::EMBEDDED_PUBLIC_KEY_B64;
use crate::update::version;
use crate::update::{EventHandler, UpdateConfig, UpdateEvent, RELEASE_PAGE};

/// 清单、签名与下载共用的重试策略（最多 3 次尝试，间隔 2s、4s 递增）
pub const RETRY_POLICY: RetryPolicy = RetryPolicy {
    max_attempts: 3,
    base_delay: Duration::from_secs(2),
    factor: 2,
};

/// 一轮检查需要的全部外部能力。生产实现是 [`DefaultUpdateIo`]，测试用假实现替换。
pub trait UpdateIo {
    /// 拉取 latest.json 的原始字节（实现内部自带重试）
    fn fetch_manifest(&mut self) -> Result<Vec<u8>, String>;

    /// 拉取 latest.sig 的文本字节（实现内部自带重试）
    fn fetch_signature(&mut self) -> Result<Vec<u8>, String>;

    /// 从 url 下载新版本 exe 到 dest，返回写入字节数
    fn download(&mut self, url: &str, dest: &Path) -> Result<u64, String>;

    /// 面板当前是否处于隐藏状态（只有隐藏时才允许重启替换）
    fn panel_hidden(&self) -> bool;

    /// 以更新器模式启动新 exe。真实实现会 spawn 子进程，之后调用方必须尽快退出。
    fn launch_updater(
        &mut self,
        new_exe: &Path,
        target: &Path,
        old_pid: u32,
        timeout_secs: u64,
    ) -> Result<(), String>;
}

/// 一轮检查的结局。失败时 [`UpdateEvent::Failed`] 事件已经发出，界面层负责提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundOutcome {
    /// 清单验签通过但版本不比当前新
    UpToDate,
    /// 新版本已下载校验完成，但面板正在显示，推迟到下一轮
    Postponed,
    /// 已启动更新器进程，调用方应尽快退出让位
    Restarting,
    /// 本轮失败（失败原因已写日志、失败事件已发出）
    Failed,
}

/// 生产实现：ureq 客户端 + 真实文件系统 + 真实进程启动。
pub struct DefaultUpdateIo {
    client: Arc<dyn HttpClient>,
    manifest_url: String,
    signature_url: String,
    panel_hidden: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl DefaultUpdateIo {
    pub fn new(
        client: Arc<dyn HttpClient>,
        manifest_url: String,
        signature_url: String,
        panel_hidden: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self {
            client,
            manifest_url,
            signature_url,
            panel_hidden,
        }
    }

    /// 清单与签名的检查地址。给测试核对接线：生产入口必须把配置里的地址传进来
    #[cfg(test)]
    pub(crate) fn sources(&self) -> (&str, &str) {
        (&self.manifest_url, &self.signature_url)
    }

    /// 带重试的拉取。清单与签名都是小文件，共用一份策略与大小上限。
    fn fetch_with_retry(&self, url: &str, what: &str) -> Result<Vec<u8>, String> {
        let client = Arc::clone(&self.client);
        with_retry(
            || client.get_bytes(url, MANIFEST_MAX_BYTES),
            |error: &HttpError| error.is_retryable(),
            &RETRY_POLICY,
            real_sleep,
        )
        .map_err(|error| format!("拉取{what}失败：{error}"))
    }
}

fn real_sleep(delay: Duration) {
    std::thread::sleep(delay);
}

impl UpdateIo for DefaultUpdateIo {
    fn fetch_manifest(&mut self) -> Result<Vec<u8>, String> {
        self.fetch_with_retry(&self.manifest_url, "更新清单")
    }

    fn fetch_signature(&mut self) -> Result<Vec<u8>, String> {
        self.fetch_with_retry(&self.signature_url, "签名文件")
    }

    fn download(&mut self, url: &str, dest: &Path) -> Result<u64, String> {
        let client = Arc::clone(&self.client);
        // 先清掉上一轮失败留下的半成品，避免旧文件干扰
        let _ = std::fs::remove_file(dest);
        with_retry(
            || client.download_to_file(url, dest, DOWNLOAD_MAX_BYTES),
            |error: &HttpError| error.is_retryable(),
            &RETRY_POLICY,
            real_sleep,
        )
        .map_err(|error| {
            // 失败的半成品没有价值，删掉防止占着几十 MB 磁盘
            let _ = std::fs::remove_file(dest);
            format!("下载新版本失败：{error}")
        })
    }

    fn panel_hidden(&self) -> bool {
        (self.panel_hidden)()
    }

    fn launch_updater(
        &mut self,
        new_exe: &Path,
        target: &Path,
        old_pid: u32,
        timeout_secs: u64,
    ) -> Result<(), String> {
        std::process::Command::new(new_exe)
            .arg("--apply-update")
            .arg(target)
            .arg("--wait-pid")
            .arg(old_pid.to_string())
            .arg("--new-exe")
            .arg(new_exe)
            .arg("--timeout")
            .arg(timeout_secs.to_string())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("启动更新器进程失败：{error}"))
    }
}

/// 计算文件的 SHA-256，小写十六进制。
fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("打开下载的文件失败：{error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("读取文件失败：{error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(bytes_to_hex(&hasher.finalize()))
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 跑一轮完整检查。公钥由调用方传入：生产入口 [`run_once_with_embedded_key`]
/// 用编译期内嵌公钥，测试传测试公钥（占位公钥没有对应的私钥，无法在测试里签出真签名）。
/// 事件在每一步发生时回调；收到 [`RoundOutcome::Restarting`] 后由调用方发 Ready
/// 事件并退出（[`super::spawn`] 里做）。
pub fn run_once_with_key(
    config: &UpdateConfig,
    io: &mut dyn UpdateIo,
    on_event: &EventHandler,
    public_key_b64: &str,
) -> RoundOutcome {
    // 第 1、2 步：拉原始字节。任何一步失败都放弃本轮（方案 9.3）
    let raw = match io.fetch_manifest() {
        Ok(raw) => raw,
        Err(error) => return fail_round(&error, on_event, RELEASE_PAGE),
    };
    let signature = match io.fetch_signature() {
        Ok(sig) => sig,
        Err(error) => return fail_round(&error, on_event, RELEASE_PAGE),
    };

    // 第 3 步：先验签（对原始字节），通过后才解析（方案 9.3 / 对抗审查 F3）。
    // 验签失败只记日志、不发失败事件也不打扰用户——大概率是发布方还没发版
    // 或清单正在被替换，下一轮自然恢复。
    let signature_text = String::from_utf8_lossy(&signature).trim().to_string();
    if !manifest::verify_bytes(&raw, &signature_text, public_key_b64) {
        eprintln!("[更新] 清单验签失败，本轮结束");
        return RoundOutcome::Failed;
    }
    let info = match manifest::parse(&raw) {
        Ok(info) => info,
        Err(error) => return fail_round(&error, on_event, RELEASE_PAGE),
    };

    // 第 4 步：版本比较
    if !version::is_newer(&info.version, &config.current_version) {
        return RoundOutcome::UpToDate;
    }

    // 第 5 步：后台下载 + SHA-256 校验
    on_event(UpdateEvent::Downloading {
        version: info.version.clone(),
    });
    let dest: PathBuf = config.download_dir.join("IconDock.new.exe");
    if let Err(error) = io.download(&info.url, &dest) {
        return fail_round(&error, on_event, &info.release_page);
    }
    let actual_hash = match sha256_file_hex(&dest) {
        Ok(hash) => hash,
        Err(error) => {
            let _ = std::fs::remove_file(&dest);
            return fail_round(&error, on_event, &info.release_page);
        }
    };
    // 清单里的哈希统一按小写比较，兼容发布方写大写
    if actual_hash != info.sha256.trim().to_ascii_lowercase() {
        let _ = std::fs::remove_file(&dest);
        let error = format!(
            "SHA-256 校验不一致（清单 {}，实际 {actual_hash}），已删除下载文件",
            info.sha256.trim()
        );
        return fail_round(&error, on_event, &info.release_page);
    }

    // 第 6 步：面板隐藏时才替换；正显示就推迟到下一轮（不打断用户操作）
    if !io.panel_hidden() {
        eprintln!("[更新] 新版本已就绪，面板正在显示，推迟重启替换到下一轮");
        return RoundOutcome::Postponed;
    }

    // 第 7 步：以更新器模式启动新 exe，把替换交给它。
    // 先发 Ready（版本号只有这里拿得到），调用方收到 Restarting 后尽快退出
    let pid = std::process::id();
    if let Err(error) =
        io.launch_updater(&dest, &config.target_exe, pid, config.updater_timeout_secs)
    {
        return fail_round(&error, on_event, &info.release_page);
    }
    on_event(UpdateEvent::Ready {
        version: info.version.clone(),
    });
    RoundOutcome::Restarting
}

/// 失败的统一出口：记日志、发失败事件（带发布页链接）、返回 Failed。
fn fail_round(error: &str, on_event: &EventHandler, release_page: &str) -> RoundOutcome {
    eprintln!("[更新] {error}");
    on_event(UpdateEvent::Failed {
        release_page: release_page.to_string(),
    });
    RoundOutcome::Failed
}

/// 生产入口：用编译期内嵌公钥跑一轮。
pub fn run_once_with_embedded_key(
    config: &UpdateConfig,
    io: &mut dyn UpdateIo,
    on_event: &EventHandler,
) -> RoundOutcome {
    run_once_with_key(config, io, on_event, EMBEDDED_PUBLIC_KEY_B64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::cell::RefCell;
    use std::fs;

    /// 固定测试种子，与 manifest.rs 测试保持一致
    const TEST_SEED: [u8; 32] = *b"icondock-update-test-seed-00032!";

    fn b64_encode(data: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[(n >> 18) as usize & 63] as char);
            out.push(TABLE[(n >> 12) as usize & 63] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(n >> 6) as usize & 63] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[n as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn test_public_key() -> String {
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        b64_encode(&signing_key.verifying_key().to_bytes())
    }

    fn sha256_hex_of(data: &[u8]) -> String {
        bytes_to_hex(&Sha256::digest(data))
    }

    /// 假 IO：全部行为可预设，记录调用，绝不联网、绝不 spawn 真实进程。
    /// 下载是把预设内容写到目标文件（走真实 fs，测试放在临时目录）。
    struct FakeIo {
        manifest: Result<Vec<u8>, String>,
        /// Some(固定签名文本) = 故意给无效签名；None = 用测试私钥对清单真实签名
        signature: Option<Result<Vec<u8>, String>>,
        download_payload: Vec<u8>,
        download_fails: bool,
        hidden: bool,
        launch_calls: RefCell<Vec<(PathBuf, PathBuf, u32, u64)>>,
        downloaded_path: RefCell<Option<PathBuf>>,
    }

    impl FakeIo {
        const PAYLOAD: &'static [u8] = b"fake-new-exe-bytes";

        fn manifest_bytes() -> Vec<u8> {
            format!(
                r#"{{"version":"9.9.9","url":"https://example.com/IconDock.exe","sha256":"{}","release_page":"https://example.com/releases"}}"#,
                sha256_hex_of(Self::PAYLOAD)
            )
            .into_bytes()
        }

        fn new() -> Self {
            Self {
                manifest: Ok(Self::manifest_bytes()),
                signature: None,
                download_payload: Self::PAYLOAD.to_vec(),
                download_fails: false,
                hidden: true,
                launch_calls: RefCell::new(Vec::new()),
                downloaded_path: RefCell::new(None),
            }
        }

        /// 清单换成指定内容（配合构造哈希不符等场景）
        fn with_manifest_json(mut self, json: String) -> Self {
            self.manifest = Ok(json.into_bytes());
            self
        }
    }

    impl UpdateIo for FakeIo {
        fn fetch_manifest(&mut self) -> Result<Vec<u8>, String> {
            self.manifest.clone()
        }

        fn fetch_signature(&mut self) -> Result<Vec<u8>, String> {
            if let Some(preset) = &self.signature {
                return preset.clone();
            }
            // 默认：用测试私钥对清单原始字节真实签名（base64）
            let raw = self.manifest.as_ref().expect("签名场景要求清单成功");
            let signing_key = SigningKey::from_bytes(&TEST_SEED);
            Ok(b64_encode(&signing_key.sign(raw).to_bytes()).into_bytes())
        }

        fn download(&mut self, _url: &str, dest: &Path) -> Result<u64, String> {
            if self.download_fails {
                return Err("下载新版本失败：模拟的网络中断".to_string());
            }
            *self.downloaded_path.borrow_mut() = Some(dest.to_path_buf());
            fs::write(dest, &self.download_payload).expect("写假下载文件失败");
            Ok(self.download_payload.len() as u64)
        }

        fn panel_hidden(&self) -> bool {
            self.hidden
        }

        fn launch_updater(
            &mut self,
            new_exe: &Path,
            target: &Path,
            old_pid: u32,
            timeout_secs: u64,
        ) -> Result<(), String> {
            self.launch_calls.borrow_mut().push((
                new_exe.to_path_buf(),
                target.to_path_buf(),
                old_pid,
                timeout_secs,
            ));
            Ok(())
        }
    }

    fn test_config(download_dir: &std::path::Path) -> UpdateConfig {
        UpdateConfig {
            manifest_url: "https://example.com/latest.json".to_string(),
            signature_url: "https://example.com/latest.sig".to_string(),
            current_version: "1.0.0".to_string(),
            download_dir: download_dir.to_path_buf(),
            target_exe: PathBuf::from("C:/fake/IconDock.exe"),
            first_delay: Duration::from_secs(60),
            interval: Duration::from_secs(900),
            updater_timeout_secs: 10,
            auto_update: true,
        }
    }

    fn collect_events() -> (
        EventHandler,
        std::sync::Arc<std::sync::Mutex<Vec<UpdateEvent>>>,
    ) {
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&events);
        (
            Box::new(move |event| {
                sink.lock().expect("事件锁被毒化").push(event);
            }),
            events,
        )
    }

    /// 用测试公钥跑一轮（占位公钥没有对应私钥，测试必须换成测试公钥）
    fn run_test_round(
        config: &UpdateConfig,
        io: &mut dyn UpdateIo,
        on_event: &EventHandler,
    ) -> RoundOutcome {
        run_once_with_key(config, io, on_event, &test_public_key())
    }

    #[test]
    fn 有新版本且全部成功_启动更新器() {
        let mut io = FakeIo::new();
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Restarting);
        let calls = io.launch_calls.borrow();
        assert_eq!(calls.len(), 1, "应恰好启动一次更新器");
        let (new_exe, target, pid, timeout) = &calls[0];
        assert_eq!(new_exe.file_name().unwrap(), "IconDock.new.exe");
        assert_eq!(target, &config.target_exe);
        assert_eq!(*timeout, 10);
        assert!(*pid > 0);
        // 事件顺序：Downloading（开始下载）→ Ready（即将重启）
        let events = events.lock().expect("事件锁被毒化");
        assert_eq!(events.len(), 2);
        assert!(matches!(&events[0], UpdateEvent::Downloading { version } if version == "9.9.9"));
        assert!(matches!(&events[1], UpdateEvent::Ready { version } if version == "9.9.9"));
        // 下载目标落在配置的目录
        let dest = io.downloaded_path.borrow().clone().unwrap();
        assert_eq!(dest.parent().unwrap(), config.download_dir);
    }

    #[test]
    fn 无新版本_不发事件不下载() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let mut config = test_config(dir.path());
        config.current_version = "9.9.9".to_string();
        let mut io = FakeIo::new();
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::UpToDate);
        assert_eq!(io.launch_calls.borrow().len(), 0);
        assert!(
            events.lock().expect("事件锁被毒化").is_empty(),
            "无新版本不应发事件"
        );
    }

    #[test]
    fn 旧版本清单_不发事件() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let mut config = test_config(dir.path());
        config.current_version = "100.0.0".to_string();
        let mut io = FakeIo::new();
        let (on_event, events) = collect_events();
        assert_eq!(
            run_test_round(&config, &mut io, &on_event),
            RoundOutcome::UpToDate
        );
        assert!(events.lock().expect("事件锁被毒化").is_empty());
    }

    #[test]
    fn 验签失败_本轮结束不发失败事件() {
        let mut io = FakeIo::new();
        // 故意给一个无效签名
        io.signature = Some(Ok(vec![b'X'; 96]));
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Failed);
        assert_eq!(
            io.launch_calls.borrow().len(),
            0,
            "验签失败不应走到下载与启动"
        );
        assert!(
            events.lock().expect("事件锁被毒化").is_empty(),
            "验签失败只记日志，不发失败事件"
        );
    }

    #[test]
    fn 拉清单失败_发失败事件() {
        let mut io = FakeIo::new();
        io.manifest = Err("拉取更新清单失败：网络错误".to_string());
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Failed);
        assert!(matches!(
            &events.lock().expect("事件锁被毒化")[0],
            UpdateEvent::Failed { release_page } if release_page == RELEASE_PAGE
        ));
    }

    #[test]
    fn 拉签名失败_发失败事件() {
        let mut io = FakeIo::new();
        io.signature = Some(Err("拉取签名文件失败：网络错误".to_string()));
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        assert_eq!(
            run_test_round(&config, &mut io, &on_event),
            RoundOutcome::Failed
        );
        assert!(matches!(
            &events.lock().expect("事件锁被毒化")[0],
            UpdateEvent::Failed { .. }
        ));
    }

    #[test]
    fn 下载失败_发失败事件并带清单里的发布页() {
        let mut io = FakeIo::new();
        io.download_fails = true;
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Failed);
        let events = events.lock().expect("事件锁被毒化");
        assert!(matches!(&events[0], UpdateEvent::Downloading { .. }));
        assert!(matches!(
            &events[1],
            UpdateEvent::Failed { release_page } if release_page == "https://example.com/releases"
        ));
    }

    #[test]
    fn 哈希不符_发失败事件并删除文件() {
        // 清单声称的哈希与 FakeIo 实际写下的内容不一致
        let bad_json = format!(
            r#"{{"version":"9.9.9","url":"https://example.com/x","sha256":"{}","release_page":"https://example.com/releases"}}"#,
            sha256_hex_of(b"different-bytes")
        );
        let mut io = FakeIo::new().with_manifest_json(bad_json);
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Failed);
        let dest = io.downloaded_path.borrow().clone().unwrap();
        assert!(!dest.exists(), "哈希不符的下载文件应被删除");
        assert!(matches!(
            &events.lock().expect("事件锁被毒化")[1],
            UpdateEvent::Failed { .. }
        ));
    }

    #[test]
    fn 哈希一致_大小写不敏感() {
        let upper = sha256_hex_of(FakeIo::PAYLOAD).to_ascii_uppercase();
        let json = format!(
            r#"{{"version":"9.9.9","url":"https://example.com/x","sha256":"{upper}","release_page":"https://example.com/releases"}}"#
        );
        let mut io = FakeIo::new().with_manifest_json(json);
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, _) = collect_events();
        assert_eq!(
            run_test_round(&config, &mut io, &on_event),
            RoundOutcome::Restarting
        );
    }

    #[test]
    fn 面板正在显示_推迟不发失败事件() {
        let mut io = FakeIo::new();
        io.hidden = false;
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Postponed);
        assert_eq!(io.launch_calls.borrow().len(), 0, "推迟不应启动更新器");
        // 推迟不算失败：只有 Downloading，没有 Failed 与 Ready
        let events = events.lock().expect("事件锁被毒化");
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], UpdateEvent::Downloading { .. }));
    }

    #[test]
    fn 启动更新器失败_发失败事件() {
        struct LaunchFails {
            inner: FakeIo,
        }
        impl UpdateIo for LaunchFails {
            fn fetch_manifest(&mut self) -> Result<Vec<u8>, String> {
                self.inner.fetch_manifest()
            }
            fn fetch_signature(&mut self) -> Result<Vec<u8>, String> {
                self.inner.fetch_signature()
            }
            fn download(&mut self, url: &str, dest: &Path) -> Result<u64, String> {
                self.inner.download(url, dest)
            }
            fn panel_hidden(&self) -> bool {
                true
            }
            fn launch_updater(&mut self, _: &Path, _: &Path, _: u32, _: u64) -> Result<(), String> {
                Err("启动更新器进程失败：模拟的 spawn 错误".to_string())
            }
        }
        let mut io = LaunchFails {
            inner: FakeIo::new(),
        };
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let config = test_config(dir.path());
        let (on_event, events) = collect_events();
        let outcome = run_test_round(&config, &mut io, &on_event);
        assert_eq!(outcome, RoundOutcome::Failed);
        let events = events.lock().expect("事件锁被毒化");
        assert!(matches!(&events[0], UpdateEvent::Downloading { .. }));
        assert!(matches!(&events[1], UpdateEvent::Failed { .. }));
    }

    #[test]
    fn sha256_校验_一致与不一致() {
        let dir = tempfile::tempdir().expect("建临时目录失败");
        let file = dir.path().join("data.bin");
        fs::write(&file, b"hello icondock").expect("写文件失败");
        let actual = sha256_file_hex(&file).expect("应能算哈希");
        assert_eq!(actual, sha256_hex_of(b"hello icondock"));
        assert_ne!(actual, sha256_hex_of(b"hello icondoc!"));
        assert_eq!(actual.len(), 64);
    }

    #[test]
    fn 下载目录无权限时哈希读取失败走失败路径() {
        // 指向一个不存在的文件路径：sha256_file_hex 应报错而不是 panic
        assert!(sha256_file_hex(Path::new("Z:/no/such/file.exe")).is_err());
    }
}
