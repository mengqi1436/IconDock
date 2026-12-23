//! 开发辅助命令，用 `cargo xtask <子命令>` 运行。M0 骨架，子命令在 M6 实现：
//! `keygen` 生成 ed25519 密钥对，`sign` 给 `latest.json` 的原始字节签名。

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("用法：cargo xtask <keygen|sign>");
    ExitCode::from(2)
}
