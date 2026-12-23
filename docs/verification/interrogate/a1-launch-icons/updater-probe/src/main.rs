// A1 探针 C：更新模块依赖链（ureq+rustls / serde_json / sha2 / ed25519-dalek）
// 在 +crt-static 下能否 release 构建并运行。
// 运行内容：
//   1) 对一个公开 raw 文件发 GET，打印状态码与前 60 字节
//   2) 对一段字节（模拟清单规范化 JSON）做 ed25519 签名再验签，打印结果
//   3) 打印 SHA-256 摘要与 serde_json 解析结果
fn main() {
    println!("=== A1 探针 C：更新器依赖链（crt-static release）===");

    // 1. HTTPS GET（rustls）
    match ureq::get("https://raw.githubusercontent.com/rust-lang/rust/master/README.md").call() {
        Ok(resp) => {
            let status = resp.status();
            let body = resp.into_body().read_to_string().unwrap_or_default();
            println!(
                "GET raw 文件：status={}，body_len={}，head={:?}",
                status,
                body.len(),
                body.chars().take(60).collect::<String>()
            );
        }
        Err(e) => println!("GET 失败：{}", e),
    }

    // 2. ed25519 签名 + 验签（固定 32 字节种子，等价 xtask 内嵌公钥/私钥分离的场景）
    let seed: [u8; 32] = [
        0x9d, 0x61, 0x91, 0x9c, 0xd4, 0x21, 0x4e, 0xe2, 0x71, 0x26, 0xd5, 0x5c, 0x25, 0xdc,
        0x2e, 0x9b, 0x18, 0xc0, 0x2f, 0xac, 0x12, 0x4a, 0xd8, 0x2e, 0x9a, 0x17, 0xea, 0x7a,
        0x2b, 0x59, 0xc3, 0x18,
    ];
    use ed25519_dalek::Signer as _;
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
    let vk = ed25519_dalek::VerifyingKey::from(&sk);
    let manifest = br#"{"version":"1.2.0","url":"https://example.com/IconDock.exe","sha256":"ab12"}"#;
    let sig = sk.sign(manifest);
    let ok = vk.verify_strict(manifest, &sig).is_ok();
    let tampered = vk.verify_strict(br#"{"version":"9.9.9"}"#, &sig).is_err();
    println!(
        "ed25519：公钥 hex={}，验签（原文）={}，验签（篡改应拒绝）={}",
        hex(&vk.to_bytes()),
        ok,
        tampered
    );

    // 3. SHA-256 + serde_json（清单解析与校验链）
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(manifest);
    let parsed: serde_json::Value = serde_json::from_slice(manifest).unwrap();
    println!(
        "sha256 hex={}；serde_json 解析 version={} url={}",
        hex(&digest),
        parsed["version"].as_str().unwrap_or("<无>"),
        parsed["url"].as_str().unwrap_or("<无>")
    );
    println!("=== 探针 C 完成 ===");
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}
