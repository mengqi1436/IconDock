//! 开发辅助命令，用 `cargo xtask <子命令>` 运行（DESIGN.md 9.3 / 9.4）：
//!
//! - `keygen`：生成一对 ed25519 签名密钥。公钥贴进应用内嵌位置，私钥存 GitHub Secrets。
//! - `sign <latest.json>`：用环境变量 `ICONDOCK_SIGNING_KEY` 里的私钥给清单的
//!   原始字节签名，把 base64 签名写到同目录的 `latest.sig`。
//!
//! 运行方式：仓库根还没有 `cargo xtask` 别名时，用
//! `cargo run -p xtask -- keygen` 等价执行（别名由根 Cargo.toml 的 `[alias]` 提供）。

mod b64;
mod keygen;
mod rng;
mod sign;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") => keygen::run(),
        Some("sign") => match args.get(1) {
            Some(path) => sign::run(path),
            None => {
                eprintln!("用法：cargo xtask sign <latest.json 路径>");
                ExitCode::from(2)
            }
        },
        _ => {
            eprintln!("用法：cargo xtask <keygen | sign <latest.json 路径>>");
            ExitCode::from(2)
        }
    }
}

/// 十六进制编码（测试与调试输出用）
#[cfg(test)]
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 守住 hex_encode 的正确性（sign 的测试用它对照 sha2 已知向量）
    #[test]
    fn hex_编码() {
        assert_eq!(hex_encode(&[0x00, 0xff, 0x10]), "00ff10");
        assert_eq!(hex_encode(&[]), "");
    }
}
