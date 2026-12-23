//! `cargo xtask sign <latest.json>`：给更新清单的**原始字节**做 ed25519 签名
//! （方案 9.3 与对抗审查 F3：签名对象是文件原始字节，绝不做任何重新序列化，
//! 否则清单将来加字段后老版本验签会失败）。
//!
//! 私钥从环境变量 `ICONDOCK_SIGNING_KEY`（base64，32 字节）读取，
//! 签名以 base64 写到清单同目录的 `latest.sig`。

use std::path::Path;
use std::process::ExitCode;

use ed25519_dalek::{Signer, SigningKey};

use crate::b64;

/// 私钥环境变量名，与 CI 工作流及 keygen 的提示一致
pub const KEY_ENV_VAR: &str = "ICONDOCK_SIGNING_KEY";

pub fn run(manifest_path: &str) -> ExitCode {
    let key_input = match std::env::var(KEY_ENV_VAR) {
        Ok(value) => value,
        Err(_) => {
            eprintln!(
                "未设置环境变量 {KEY_ENV_VAR}（base64 私钥，由 cargo xtask keygen 生成后存入 GitHub Secrets）"
            );
            return ExitCode::from(1);
        }
    };
    let seed = match private_key_seed(&key_input) {
        Ok(seed) => seed,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(1);
        }
    };
    let raw = match std::fs::read(manifest_path) {
        Ok(raw) => raw,
        Err(error) => {
            eprintln!("读清单文件 {manifest_path} 失败：{error}");
            return ExitCode::from(1);
        }
    };
    // 签名前校验一下是合法 JSON：防止把写坏的清单签出去发到线上
    if let Err(error) = serde_json::from_slice::<serde_json::Value>(&raw) {
        eprintln!("文件不是合法的 JSON，拒绝签名：{error}");
        return ExitCode::from(1);
    }
    let signature_b64 = match sign_bytes(&seed, &raw) {
        Ok(sig) => sig,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(1);
        }
    };
    let signature_path = signature_path_for(manifest_path);
    if let Err(error) = std::fs::write(&signature_path, &signature_b64) {
        eprintln!("写签名文件 {} 失败：{error}", signature_path.display());
        return ExitCode::from(1);
    }
    eprintln!(
        "签名完成：{manifest_path}（{} 字节）-> {}",
        raw.len(),
        signature_path.display()
    );
    eprintln!("请把 latest.json 与 latest.sig 一起上传到仓库的 update/ 目录。");
    ExitCode::SUCCESS
}

/// 从 base64 文本解析出 32 字节私钥种子（verify 的测试复用它验证测试种子的往返）
pub(crate) fn private_key_seed(key_input: &str) -> Result<[u8; 32], String> {
    let bytes = b64::decode(key_input).map_err(|error| format!("私钥 base64 解码失败：{error}"))?;
    if bytes.len() != 32 {
        return Err(format!(
            "私钥解码后必须是 32 字节，实际 {} 字节",
            bytes.len()
        ));
    }
    // 上面已检查长度恰为 32，try_into 不会失败
    Ok(bytes.try_into().expect("长度已检查为 32 字节"))
}

/// 对原始字节签名，返回 base64 签名文本。
/// 只碰原始字节：读进来是什么就签什么，不做解析、不做重新序列化。
fn sign_bytes(seed: &[u8; 32], raw: &[u8]) -> Result<String, String> {
    let signing_key = SigningKey::from_bytes(seed);
    Ok(b64::encode(&signing_key.sign(raw).to_bytes()))
}

/// 签名文件路径：与清单同目录的 latest.sig
fn signature_path_for(manifest_path: &str) -> std::path::PathBuf {
    Path::new(manifest_path).with_file_name("latest.sig")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, VerifyingKey};
    use sha2::{Digest, Sha256};

    /// 测试用的"keygen"：拿 rng 的种子当私钥（keygen 的核心就是产这个种子）
    fn seed_from_keygen() -> [u8; 32] {
        crate::rng::random_seed().expect("系统随机源在这台机器上应当可用")
    }

    /// 复刻应用侧 verify_bytes 的验证路径（ed25519-dalek verify_strict 对原始字节）。
    /// icondock-app 不能被 xtask 依赖（会拖进 Slint 全家桶），两边逻辑保持一致即可。
    fn verify_like_app(raw: &[u8], signature_b64: &str, public_key: &VerifyingKey) -> bool {
        let bytes = match crate::b64::decode(signature_b64) {
            Ok(bytes) if bytes.len() == 64 => bytes,
            _ => return false,
        };
        let array: [u8; 64] = match bytes.try_into() {
            Ok(array) => array,
            Err(_) => return false,
        };
        public_key
            .verify_strict(raw, &Signature::from_bytes(&array))
            .is_ok()
    }

    #[test]
    fn keygen_之后签名_应用侧验签通过() {
        // 完整链路：keygen 出种子 -> sign 原始字节 -> 按应用侧的验签逻辑验签
        let seed = seed_from_keygen();
        let signing_key = SigningKey::from_bytes(&seed);
        let public_key = signing_key.verifying_key();
        let manifest = br#"{"version":"1.2.0","url":"https://example.com/IconDock.exe","sha256":"aabb","release_page":"https://example.com/releases"}"#;

        let signature_b64 = sign_bytes(&seed, manifest).expect("签名应成功");
        assert!(verify_like_app(manifest, &signature_b64, &public_key));
    }

    #[test]
    fn 清单多一个字段时原始字节省验签仍通过_对抗审查场景() {
        // 发布方将来给清单加字段：签的是原始字节，老版本对原始字节验签必须通过
        let seed = seed_from_keygen();
        let public_key = SigningKey::from_bytes(&seed).verifying_key();
        let future_manifest = br#"{"version":"1.3.0","url":"https://example.com/IconDock.exe","sha256":"ccdd","release_page":"https://example.com/releases","signed_at":"2026-12-22T15:00:00Z"}"#;
        let signature_b64 = sign_bytes(&seed, future_manifest).expect("签名应成功");
        assert!(verify_like_app(
            future_manifest,
            &signature_b64,
            &public_key
        ));
    }

    #[test]
    fn 篡改清单任一字节后验签失败() {
        let seed = seed_from_keygen();
        let public_key = SigningKey::from_bytes(&seed).verifying_key();
        let manifest = br#"{"version":"1.2.0","url":"https://example.com/x","sha256":"aabb","release_page":"https://example.com/r"}"#;
        let signature_b64 = sign_bytes(&seed, manifest).expect("签名应成功");
        // 逐字节篡改，每个位置都必须验签失败
        for index in 0..manifest.len() {
            let mut tampered = manifest.to_vec();
            tampered[index] ^= 0x01;
            assert!(
                !verify_like_app(&tampered, &signature_b64, &public_key),
                "篡改第 {index} 字节后验签应当失败"
            );
        }
    }

    #[test]
    fn 私钥解析_合法与非法() {
        let seed = seed_from_keygen();
        let encoded = crate::b64::encode(&seed);
        assert_eq!(
            private_key_seed(&encoded).expect("合法私钥应解析成功"),
            seed
        );
        // 带首尾空白（手抄环境变量常见的错）
        assert_eq!(
            private_key_seed(&format!("  {encoded}\n")).expect("应容忍空白"),
            seed
        );
        // 长度不对
        assert!(private_key_seed("Zm9vYmFy").is_err(), "4 字节不是合法私钥");
        assert!(private_key_seed("!!!!").is_err(), "非法字符应报错");
    }

    #[test]
    fn 签名文件路径与清单同目录() {
        assert_eq!(
            signature_path_for("build/update/latest.json"),
            Path::new("build/update/latest.sig")
        );
        assert_eq!(signature_path_for("latest.json"), Path::new("latest.sig"));
    }

    #[test]
    fn 签名内容确定性_同输入同输出() {
        // ed25519（RFC 8032）是确定性的：同一密钥对同一消息签名必相同
        let seed = seed_from_keygen();
        let raw = b"same bytes";
        assert_eq!(
            sign_bytes(&seed, raw).expect("签名应成功"),
            sign_bytes(&seed, raw).expect("签名应成功")
        );
        // 顺带守住 sign_bytes 确实动过原始字节（不同输入签名不同）
        assert_ne!(
            sign_bytes(&seed, raw).expect("签名应成功"),
            sign_bytes(&seed, b"other bytes").expect("签名应成功")
        );
    }

    #[test]
    fn sha256_可用_给清单哈希校验留个已知向量() {
        // xtask 声明了 sha2 依赖（历史原因保留），这条测试守住它仍可编译可用
        let digest = Sha256::digest(b"abc");
        assert_eq!(
            crate::hex_encode(&digest),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
