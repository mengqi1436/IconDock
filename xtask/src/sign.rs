//! `cargo xtask sign <latest.json>`：给更新清单文件做 ed25519 签名，私钥读环境变量 `ICONDOCK_SIGNING_KEY`（base64），签名写到同目录的 `latest.sig`。
//! 只签文件原始字节，绝不重新解析再序列化——否则格式或字段一变，老版本应用就验签不过了。

use std::path::Path;
use std::process::ExitCode;

use ed25519_dalek::{Signer, SigningKey};

use crate::b64;

/// 私钥环境变量名，CI 工作流和 GitHub Secrets 用的都是这个名，不能乱改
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
    // 签名前先确认是合法 JSON，免得把写坏的清单签好发上线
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

pub(crate) fn private_key_seed(key_input: &str) -> Result<[u8; 32], String> {
    let bytes = b64::decode(key_input).map_err(|error| format!("私钥 base64 解码失败：{error}"))?;
    if bytes.len() != 32 {
        return Err(format!(
            "私钥解码后必须是 32 字节，实际 {} 字节",
            bytes.len()
        ));
    }
    Ok(bytes.try_into().expect("长度已检查为 32 字节"))
}

fn sign_bytes(seed: &[u8; 32], raw: &[u8]) -> Result<String, String> {
    let signing_key = SigningKey::from_bytes(seed);
    Ok(b64::encode(&signing_key.sign(raw).to_bytes()))
}

fn signature_path_for(manifest_path: &str) -> std::path::PathBuf {
    Path::new(manifest_path).with_file_name("latest.sig")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, VerifyingKey};
    use sha2::{Digest, Sha256};

    fn seed_from_keygen() -> [u8; 32] {
        crate::rng::random_seed().expect("系统随机源在这台机器上应当可用")
    }

    /// 照应用里的方式验签做对照测试：xtask 不能依赖应用 crate（会拖进整个 Slint），只能两边保持一致。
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
        let seed = seed_from_keygen();
        let signing_key = SigningKey::from_bytes(&seed);
        let public_key = signing_key.verifying_key();
        let manifest = br#"{"version":"1.2.0","url":"https://example.com/IconDock.exe","sha256":"aabb","release_page":"https://example.com/releases"}"#;

        let signature_b64 = sign_bytes(&seed, manifest).expect("签名应成功");
        assert!(verify_like_app(manifest, &signature_b64, &public_key));
    }

    #[test]
    fn 清单多一个字段时原始字节省验签仍通过_对抗审查场景() {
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
        // 手抄环境变量常带首尾空格和换行，应当能正常解析
        assert_eq!(
            private_key_seed(&format!("  {encoded}\n")).expect("应容忍空白"),
            seed
        );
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
        // ed25519 是确定性算法：同一把私钥签同样的内容，结果必须一模一样
        let seed = seed_from_keygen();
        let raw = b"same bytes";
        assert_eq!(
            sign_bytes(&seed, raw).expect("签名应成功"),
            sign_bytes(&seed, raw).expect("签名应成功")
        );
        assert_ne!(
            sign_bytes(&seed, raw).expect("签名应成功"),
            sign_bytes(&seed, b"other bytes").expect("签名应成功")
        );
    }

    #[test]
    fn sha256_可用_给清单哈希校验留个已知向量() {
        // sha2 目前没在正式代码里用到，留这条测试确认这个依赖仍然能正常编译使用
        let digest = Sha256::digest(b"abc");
        assert_eq!(
            crate::hex_encode(&digest),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
