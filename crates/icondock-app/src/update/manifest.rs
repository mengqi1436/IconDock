//! 更新清单的解析与验签（方案 9.3）。
//!
//! 关键顺序：**先验签、再解析**。`latest.sig` 是对 `latest.json` 原始字节的
//! ed25519 签名，必须对收到的原始字节验签，通过之后才能 serde 反序列化。
//! 绝不能先解析再重新序列化去验签——清单将来新增任何字段，重新序列化的
//! 字节就与签名时的字节不一致，所有老版本的静默更新会静默失效
//! （对抗审查 F3 用运行实验证明过：299 字节变 264 字节，验签失败）。

use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;

use crate::update::b64;
use crate::update::public_key::EMBEDDED_PUBLIC_KEY_B64;

/// 更新清单。字段就是方案 9.3 规定的四项：版本号、下载地址、SHA-256、发布页地址。
///
/// 刻意没有 `deny_unknown_fields`：发布方将来给清单加字段时（例如 signed_at），
/// 老版本必须仍然能解析成功——前提是签名是对原始字节做的（见模块注释）。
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

/// 用编译期内嵌公钥对原始字节验签。
pub fn verify_with_embedded_key(raw: &[u8], signature_b64: &str) -> bool {
    verify_bytes(raw, signature_b64, EMBEDDED_PUBLIC_KEY_B64)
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
    // verify_strict 比 verify 多拒绝一批非规范签名，对安全场景更合适
    verifying_key.verify_strict(raw, &signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// 固定测试种子：只为单元测试可复现，绝不用于生产
    const TEST_SEED: [u8; 32] = *b"icondock-update-test-seed-00032!";

    // 应用侧的 b64 模块只提供解码（生产代码不需要编码），
    // 测试里用这份最小编码凑齐签名链路；它与 decode 的互逆性由 RFC 向量测试保证。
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
        // 对抗审查 F3 场景的基础：清单新增字段后，老版本解析不能报错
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
        // 逐字节篡改：每个位置改过的字节都必须验签失败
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
        // 对抗审查 F3 的核心场景：发布方在清单里新增 signed_at 字段。
        // 老版本代码解析这个新清单必须成功，且对原始字节验签必须通过。
        // 若实现写成"解析后重新序列化再验签"，此测试必失败（字节序变了）。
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
        // 截断的签名
        assert!(!verify_bytes(&raw, &signature[..40], &public_key));
        // 错误的公钥长度
        assert!(!verify_bytes(&raw, &signature, "Zm9vYmFy"));
    }
}
