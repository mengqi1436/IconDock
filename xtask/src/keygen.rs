//! `cargo xtask keygen`：生成一对 ed25519 签名密钥（方案 9.3）。
//!
//! 公钥贴进应用内嵌位置（`crates/icondock-app/src/update/public_key.rs`），
//! 私钥存 GitHub Secrets 的 `ICONDOCK_SIGNING_KEY`，不写进仓库。

use std::process::ExitCode;

use ed25519_dalek::SigningKey;

use crate::b64;
use crate::rng;

pub fn run() -> ExitCode {
    let seed = match rng::random_seed() {
        Ok(seed) => seed,
        Err(error) => {
            eprintln!("取系统加密随机数失败，不生成密钥：{error}");
            return ExitCode::from(1);
        }
    };
    let signing_key = SigningKey::from_bytes(&seed);
    let public_key = signing_key.verifying_key().to_bytes();
    let secret = signing_key.to_bytes();

    println!("已生成 ed25519 密钥对（base64）。");
    println!();
    println!("公钥（贴到 crates/icondock-app/src/update/public_key.rs 的");
    println!("EMBEDDED_PUBLIC_KEY_B64，替换占位公钥）：");
    println!("  {}", b64::encode(&public_key));
    println!();
    println!("私钥（存进 GitHub 仓库 Secrets 的 ICONDOCK_SIGNING_KEY，");
    println!("不要提交到仓库、不要发给任何人；CI 发版签名用）：");
    println!("  {}", b64::encode(&secret));
    println!();
    println!("生成后建议：把私钥保存到密码管理器，然后在 GitHub 仓库");
    println!("Settings -> Secrets and variables -> Actions 里新建 secret。");
    ExitCode::SUCCESS
}
