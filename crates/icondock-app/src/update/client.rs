//! HTTP 客户端：GET 清单与下载新版本，带超时、大小上限与可测的重试。
//!
//! TLS 用 ureq 的 native-tls feature（系统自带 schannel，方案 8 的拍板项），
//! 不引入 rustls / aws-lc-sys / ring。"发请求"与"等待"都做成可注入的
//! （[`HttpClient`] trait 与 [`with_retry`] 的 sleep 闭包），
//! 重试逻辑不联网、不真等就能测到（方案 9.3 的硬性要求）。

use std::fmt;
use std::path::Path;
use std::time::Duration;

use ureq::Agent;

/// ureq 3 的响应类型：它 re-export 的 http crate 的泛型 Response，body 固定为 ureq::Body
type UreqResponse = ureq::http::Response<ureq::Body>;

/// 单次 read 卡死的兜底上限：请求挂死时最迟这个时间报错
const READ_TIMEOUT_SECS: u64 = 15;
/// 清单与签名这类小文件的整次请求预算
pub const MANIFEST_TIMEOUT_SECS: u64 = 15;
/// 下载约 12 MB 的安装包的整次请求预算（本机到 GitHub 偶发中断，预算放宽）
pub const DOWNLOAD_TIMEOUT_SECS: u64 = 300;
/// 清单/签名的最大体积，远超实际需要的几百字节
pub const MANIFEST_MAX_BYTES: u64 = 64 * 1024;
/// 新版本 exe 的最大体积（设计目标约 12 MB，上限放宽到 100 MB）
pub const DOWNLOAD_MAX_BYTES: u64 = 100 * 1024 * 1024;

/// HTTP 错误分类，决定哪些失败值得重试
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpErrorKind {
    /// 连接或读取超时
    Timeout,
    /// 网络层失败（连接被重置、DNS 失败等）
    Network,
    /// HTTP 状态码非 2xx
    Status(u16),
    /// 响应超过大小上限
    TooLarge,
    /// 其他（本地文件 IO 等），一般重试也没用
    Other,
}

/// 带 `Display` 的 HTTP 错误，错误信息用中文、能直接写进日志给用户看
#[derive(Debug, Clone)]
pub struct HttpError {
    pub kind: HttpErrorKind,
    pub message: String,
}

impl HttpError {
    pub fn new(kind: HttpErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// 超时与网络中断按方案 9.3 需要递增重试；状态码、超限、本地 IO 重试无意义
    pub fn is_retryable(&self) -> bool {
        matches!(self.kind, HttpErrorKind::Timeout | HttpErrorKind::Network)
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

/// 发 HTTP 请求的抽象。生产实现是 [`UreqClient`]，测试用假实现替换。
pub trait HttpClient: Send + Sync {
    /// GET 并读取响应体，最多 max_bytes；非 2xx 返回错误
    fn get_bytes(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError>;

    /// GET 并把响应体流式写入 dest，返回写入的字节数
    fn download_to_file(&self, url: &str, dest: &Path, max_bytes: u64) -> Result<u64, HttpError>;
}

/// 真实客户端：ureq 3 + 系统 TLS。
pub struct UreqClient {
    agent: Agent,
}

impl Default for UreqClient {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqClient {
    pub fn new() -> Self {
        // 这里只启用了 native-tls 一个加密后端，ureq 的默认选择却是 Rustls。
        // 不明说的话，第一个 HTTPS 请求会在 ureq 内部 panic
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .timeout_per_read(Some(Duration::from_secs(READ_TIMEOUT_SECS)))
            .user_agent(format!("IconDock/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }

    /// 发起 GET。整次请求的预算按用途给：清单小、下载大。
    fn call(&self, url: &str, call_timeout: Duration) -> Result<UreqResponse, HttpError> {
        self.agent
            .get(url)
            .config()
            .timeout_per_call(Some(call_timeout))
            .build()
            .call()
            .map_err(classify_ureq_error)
    }
}

fn classify_ureq_error(error: ureq::Error) -> HttpError {
    match error {
        ureq::Error::StatusCode(code) => {
            HttpError::new(HttpErrorKind::Status(code), format!("HTTP 状态码 {code}"))
        }
        ureq::Error::Timeout(reason) => {
            HttpError::new(HttpErrorKind::Timeout, format!("请求超时：{reason:?}"))
        }
        ureq::Error::Io(io_error) => {
            let kind = match io_error.kind() {
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                    HttpErrorKind::Timeout
                }
                _ => HttpErrorKind::Network,
            };
            HttpError::new(kind, format!("网络错误：{io_error}"))
        }
        ureq::Error::BodyExceedsLimit(limit) => HttpError::new(
            HttpErrorKind::TooLarge,
            format!("响应超过 {limit} 字节上限"),
        ),
        other => HttpError::new(HttpErrorKind::Other, format!("请求失败：{other}")),
    }
}

fn ensure_success(response: &UreqResponse) -> Result<(), HttpError> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        // 正常走不到这里：ureq 默认把非 2xx 变成 Err(StatusCode)，双保险
        Err(HttpError::new(
            HttpErrorKind::Status(status),
            format!("HTTP 状态码 {status}"),
        ))
    }
}

fn read_limited(response: UreqResponse, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
    response
        .into_body()
        .into_with_config()
        .limit(max_bytes)
        .read_to_vec()
        .map_err(classify_ureq_error)
}

impl HttpClient for UreqClient {
    fn get_bytes(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
        let response = self.call(url, Duration::from_secs(MANIFEST_TIMEOUT_SECS))?;
        ensure_success(&response)?;
        read_limited(response, max_bytes)
    }

    fn download_to_file(&self, url: &str, dest: &Path, max_bytes: u64) -> Result<u64, HttpError> {
        use std::io::Read as _;
        use std::io::Write as _;

        let response = self.call(url, Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))?;
        ensure_success(&response)?;
        let mut reader = response
            .into_body()
            .into_with_config()
            .limit(max_bytes)
            .reader();
        let mut file = std::fs::File::create(dest).map_err(|error| {
            HttpError::new(HttpErrorKind::Other, format!("创建文件失败：{error}"))
        })?;
        let mut buffer = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let read = reader.read(&mut buffer).map_err(|error| {
                HttpError::new(HttpErrorKind::Network, format!("下载中断：{error}"))
            })?;
            if read == 0 {
                break;
            }
            total += read as u64;
            // 流式边收边查，避免超大响应把磁盘写满才报错
            if total > max_bytes {
                return Err(HttpError::new(
                    HttpErrorKind::TooLarge,
                    format!("下载超过 {max_bytes} 字节上限"),
                ));
            }
            file.write_all(&buffer[..read]).map_err(|error| {
                HttpError::new(HttpErrorKind::Other, format!("写入文件失败：{error}"))
            })?;
        }
        Ok(total)
    }
}

/// 重试策略：最多 max_attempts 次尝试，第 n 次失败后等 base_delay * factor^(n-1)。
/// 默认 3 次尝试、间隔 2 秒、4 秒（方案 9.3：按间隔递增重试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub factor: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_secs(2),
            factor: 2,
        }
    }
}

/// 带间隔递增重试的执行器。
///
/// - `operation`：要重试的操作；
/// - `is_retryable`：判断错误是否值得重试；
/// - `sleep`：等待函数，测试注入假实现，不真的等待。
///
/// 只有可重试错误才重试；次数耗尽后返回最后一次错误。
pub fn with_retry<T, E>(
    mut operation: impl FnMut() -> Result<T, E>,
    is_retryable: impl Fn(&E) -> bool,
    policy: &RetryPolicy,
    mut sleep: impl FnMut(Duration),
) -> Result<T, E> {
    let mut attempt = 1;
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) => {
                if attempt >= policy.max_attempts || !is_retryable(&error) {
                    return Err(error);
                }
                sleep(policy.base_delay * (policy.factor.pow(attempt - 1) as u32));
                attempt += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 重试_连续失败后成功() {
        let policy = RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(10),
            factor: 2,
        };
        let mut sleeps: Vec<Duration> = Vec::new();
        let mut calls = 0;
        let result = with_retry(
            || {
                calls += 1;
                if calls < 3 {
                    Err(HttpError::new(HttpErrorKind::Network, "网络中断"))
                } else {
                    Ok(42)
                }
            },
            |error| error.is_retryable(),
            &policy,
            |delay| sleeps.push(delay),
        );
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls, 3, "第三次成功，共尝试 3 次");
        // 间隔递增：10ms、20ms
        assert_eq!(
            sleeps,
            vec![Duration::from_millis(10), Duration::from_millis(20)]
        );
    }

    #[test]
    fn 重试_超过上限放弃() {
        let policy = RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(5),
            factor: 2,
        };
        let mut sleeps: Vec<Duration> = Vec::new();
        let mut calls = 0;
        let result: Result<(), HttpError> = with_retry(
            || {
                calls += 1;
                Err(HttpError::new(HttpErrorKind::Timeout, "一直超时"))
            },
            |error| error.is_retryable(),
            &policy,
            |delay| sleeps.push(delay),
        );
        assert!(result.is_err(), "耗尽次数后应返回最后一次错误");
        assert_eq!(calls, 3);
        assert_eq!(sleeps.len(), 2, "3 次尝试之间只有 2 次等待");
        assert_eq!(
            sleeps,
            vec![Duration::from_millis(5), Duration::from_millis(10)]
        );
    }

    #[test]
    fn 重试_不可重试错误立即放弃() {
        let policy = RetryPolicy::default();
        let mut calls = 0;
        let result: Result<(), HttpError> = with_retry(
            || {
                calls += 1;
                Err(HttpError::new(HttpErrorKind::Status(404), "清单不存在"))
            },
            |error| error.is_retryable(),
            &policy,
            |_| panic!("不可重试错误不应等待"),
        );
        assert!(result.is_err());
        assert_eq!(calls, 1, "404 不应重试");
    }

    #[test]
    fn 重试_一次成功不等待() {
        let policy = RetryPolicy::default();
        let mut calls = 0;
        let result: Result<u8, HttpError> = with_retry(
            || {
                calls += 1;
                Ok(7)
            },
            |error: &HttpError| error.is_retryable(),
            &policy,
            |_| panic!("成功不应等待"),
        );
        assert_eq!(result.unwrap(), 7);
        assert_eq!(calls, 1);
    }

    /// 其余测试都注入假的客户端，走不到真实的加密配置，唯一联网的那个又默认不跑，
    /// 所以这里不靠网络钉住 `UreqClient::new` 的加密选择（为什么必须是它见那边的注释）
    #[test]
    fn 真实客户端用的是系统自带的加密() {
        assert_eq!(
            UreqClient::new().agent.config().tls_config().provider(),
            ureq::tls::TlsProvider::NativeTls
        );
    }

    /// 联网测试：本机到 GitHub 的连接不稳定，失败不代表代码有问题，默认不跑
    /// （`cargo test -p icondock-app -- --ignored` 手动验证，方案 8 要求换
    /// native-tls 后重验 HTTPS 连通性）。
    #[test]
    #[ignore = "需要真实网络，本机到 GitHub 的连接不稳定，CI 不跑"]
    fn 联网_get_vscode_readme() {
        let client = UreqClient::new();
        let body = client
            .get_bytes(
                "https://raw.githubusercontent.com/microsoft/vscode/main/README.md",
                1024 * 1024,
            )
            .expect("GET 应当成功");
        assert_eq!(
            body.first(),
            Some(&b'#'),
            "README 的响应应当非空且以标题开头"
        );
    }
}
