//! 更新清单的解析与验签。
//!
//! 安全红线：**必须先对收到的原始字节验签，通过后再解析 JSON**。
//! 绝不能解析后重新序列化再验签：清单一旦新增字段或字段顺序变了，重新拼出的字节
//! 就跟当初签名的字节对不上，所有老版本都会验签失败、静默收不到更新。

use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;

use crate::update::b64;

/// 更新清单：版本号、下载地址、SHA-256、发布页地址。
/// 刻意不加 `deny_unknown_fields`：以后发布方给清单加字段时，老版本也必须还能解析（见模块注释）。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub release_page: String,
}

/// 解析清单原始字节。未知字段忽略；缺字段、类型不符、非法 JSON 都算失败。
pub fn parse(raw: &[u8]) -> Result<Manifest, String> {
    serde_json::from_slice(raw).map_err(|error| format!("更新清单解析失败：{error}"))
}

/// 用给定公钥（base64）对原始字节验签。任何一步失败都返回 false。
pub fn verify_bytes(raw: &[u8], signature_b64: &str, public_key_b64: &str) -> bool {
    let key_bytes = match b64::decode(public_key_b64) {
        Ok(bytes) if bytes.len() == 32 => bytes,
        _ => return false,
    };
    let key_array: [u8; 32] = match key_bytes.try_into() {
        Ok(array) => array,
        Err(_) => return false,
    };
    let verifying_key = match VerifyingKey::from_bytes(&key_array) {
        Ok(key) => key,
        Err(_) => return false,
    };
    let signature_bytes = match b64::decode(signature_b64) {
        Ok(bytes) if bytes.len() == 64 => bytes,
        _ => return false,
    };
    let signature_array: [u8; 64] = match signature_bytes.try_into() {
        Ok(array) => array,
        Err(_) => return false,
    };
    let signature = Signature::from_bytes(&signature_array);
    // 严格验签：把非规范编码的签名也一并拒掉，防止签名被改成另一个形式蒙混过关
    verifying_key.verify_strict(raw, &signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// 仅用于单元测试的固定种子，严禁用于正式签名
    const TEST_SEED: [u8; 32] = *b"icondock-update-test-seed-00032!";

    // 生产只用解码，测试里自带最简 base64 编码来造签名。
    fn b64_encode_for_test(data: &[u8]) -> String {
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
        b64_encode_for_test(&signing_key.verifying_key().to_bytes())
    }

    fn test_sign(message: &[u8]) -> String {
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        b64_encode_for_test(&signing_key.sign(message).to_bytes())
    }

    fn sample_manifest_bytes() -> Vec<u8> {
        br#"{"version":"1.2.0","url":"https://github.com/mengqi1436/IconDock/releases/download/v1.2.0/IconDock.exe","sha256":"aabb","release_page":"https://github.com/mengqi1436/IconDock/releases/latest"}"#
            .to_vec()
    }

    #[test]
    fn 正常解析() {
        let manifest = parse(&sample_manifest_bytes()).expect("应当解析成功");
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.sha256, "aabb");
        assert!(manifest.url.starts_with("https://"));
        assert!(manifest.release_page.ends_with("latest"));
    }

    #[test]
    fn 缺字段解析失败() {
        let raw = br#"{"version":"1.2.0","url":"https://example.com"}"#;
        assert!(parse(raw).is_err());
    }

    #[test]
    fn 多出未知字段仍能解析() {
        let raw = br#"{"version":"1.3.0","url":"https://example.com","sha256":"cc","release_page":"https://example.com/r","signed_at":"2026-12-22T15:00:00Z"}"#;
        let manifest = parse(raw).expect("未知字段应被忽略");
        assert_eq!(manifest.version, "1.3.0");
    }

    #[test]
    fn 非法_json_解析失败() {
        assert!(parse(b"not json at all").is_err());
        assert!(parse(br#"{"version": 123}"#).is_err());
    }

    #[test]
    fn 正确签名验签通过() {
        let raw = sample_manifest_bytes();
        let signature = test_sign(&raw);
        assert!(verify_bytes(&raw, &signature, &test_public_key()));
    }

    #[test]
    fn 改动任意一个字节都失败() {
        let raw = sample_manifest_bytes();
        let signature = test_sign(&raw);
        let public_key = test_public_key();
        for index in 0..raw.len() {
            let mut tampered = raw.clone();
            tampered[index] ^= 0x01;
            assert!(
                !verify_bytes(&tampered, &signature, &public_key),
                "篡改第 {index} 字节后验签应当失败"
            );
        }
    }

    #[test]
    fn 清单多一个字段时旧结构体仍验签通过_对抗审查场景() {
        // 清单新增 signed_at 字段后，旧结构体解析和原始字节验签都必须通过（若改成重新序列化再验签这里必挂）
        let raw = br#"{"version":"1.3.0","url":"https://example.com/IconDock.exe","sha256":"ccdd","release_page":"https://example.com/releases","signed_at":"2026-12-22T15:00:00Z"}"#;
        let signature = test_sign(raw);
        let public_key = test_public_key();

        let manifest = parse(raw).expect("多字段清单应能被旧结构体解析");
        assert_eq!(manifest.version, "1.3.0");
        assert!(
            verify_bytes(raw, &signature, &public_key),
            "对原始字节验签应通过"
        );
    }

    #[test]
    fn 长度不对的签名与公钥直接拒绝() {
        let raw = sample_manifest_bytes();
        let signature = test_sign(&raw);
        let public_key = test_public_key();
        assert!(!verify_bytes(&raw, &signature[..40], &public_key));
        assert!(!verify_bytes(&raw, &signature, "Zm9vYmFy"));
    }
}
