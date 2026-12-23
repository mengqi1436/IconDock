//! `cargo xtask verify <latest.json>`：发布流程自检（方案 9.4）。
//!
//! 读清单与同目录的 `latest.sig`，用**与应用内嵌同一份**的公钥（相对路径
//! `include_str!` 引 `crates/icondock-app/src/update/public_key.txt`）对原始
//! 字节做 ed25519 验签；通过后解析 JSON 并打印四个字段。任何一步失败都以
//! 非零退出码结束。签名之后立刻验证，防止把坏清单发出去。
//!
//! 验签逻辑与应用侧 `icondock-app::update::manifest::verify_bytes` 保持一致
//! （ed25519 `verify_strict` 对原始字节）；xtask 不能依赖应用 crate（会拖进
//! Slint 全家桶），所以这里独立实现，靠同源公钥文件与双方测试保持一致。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ed25519_dalek::{Signature, VerifyingKey};

use crate::b64;

/// 共享公钥：与应用内嵌的是同一个文件，保证发布自检与应用验签用同一把钥匙。
/// `trim_ascii` 是 const fn（`trim` 不是），且 base64 文件只会混入 ASCII 空白。
pub const PUBLIC_KEY_B64: &str =
    include_str!("../../crates/icondock-app/src/update/public_key.txt").trim_ascii();

/// 清单的四个字段（与应用侧 Manifest 一致）
#[derive(Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub release_page: String,
}

/// 验签通过后解析并打印四个字段
pub fn run(manifest_path: &str) -> ExitCode {
    match verify_on_disk(manifest_path, PUBLIC_KEY_B64) {
        Ok(manifest) => {
            println!("验签通过：{}", manifest_path);
            println!("version:      {}", manifest.version);
            println!("url:          {}", manifest.url);
            println!("sha256:       {}", manifest.sha256);
            println!("release_page: {}", manifest.release_page);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("验证失败：{error}");
            ExitCode::from(1)
        }
    }
}

/// 磁盘上的完整校验：读清单、读同目录签名、对原始字节验签、解析。
/// `public_key_b64` 作为参数传入（生产用 [`PUBLIC_KEY_B64`]，测试用测试公钥——
/// 占位公钥没有对应的私钥，无法直接构造通过用例）。
fn verify_on_disk(manifest_path: &str, public_key_b64: &str) -> Result<Manifest, String> {
    let raw = std::fs::read(manifest_path)
        .map_err(|error| format!("读清单文件 {manifest_path} 失败：{error}"))?;
    let signature_path = signature_path_for(manifest_path);
    let signature_raw = std::fs::read(&signature_path).map_err(|error| {
        format!(
            "读签名文件 {} 失败：{error}（先用 cargo xtask sign 生成）",
            signature_path.display()
        )
    })?;
    let signature_b64 = String::from_utf8_lossy(&signature_raw).trim().to_string();
    if signature_b64.is_empty() {
        return Err(format!("签名文件 {} 是空的", signature_path.display()));
    }
    verify_and_parse(&raw, &signature_b64, public_key_b64)
}

/// 纯函数：对原始字节 ed25519 验签（verify_strict），通过后解析四字段。
fn verify_and_parse(
    raw: &[u8],
    signature_b64: &str,
    public_key_b64: &str,
) -> Result<Manifest, String> {
    if !verify_bytes(raw, signature_b64, public_key_b64) {
        return Err("ed25519 验签失败：清单与签名不匹配（文件字节、公钥或签名有误）".to_string());
    }
    // 手工从 Value 提取四字段而不是 derive Deserialize：xtask 不直接依赖 serde
    // （约束：不新增依赖）。Value 解析天然忽略未知字段，与应用侧语义一致。
    let value: serde_json::Value =
        serde_json::from_slice(raw).map_err(|error| format!("清单不是合法 JSON：{error}"))?;
    let field = |name: &str| -> Result<String, String> {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("清单缺字符串字段 {name} 或类型不符"))
    };
    Ok(Manifest {
        version: field("version")?,
        url: field("url")?,
        sha256: field("sha256")?,
        release_page: field("release_page")?,
    })
}

/// 与应用侧 manifest::verify_bytes 逐行等价的验签。任何一步失败都返回 false。
fn verify_bytes(raw: &[u8], signature_b64: &str, public_key_b64: &str) -> bool {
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
    // verify_strict 比 verify 多拒绝一批非规范签名，与应用侧一致
    verifying_key.verify_strict(raw, &signature).is_ok()
}

/// 签名文件路径：与清单同目录的 latest.sig（与 sign 子命令的规则一致）
fn signature_path_for(manifest_path: &str) -> PathBuf {
    Path::new(manifest_path).with_file_name("latest.sig")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// 固定测试种子：只为单元测试可复现，绝不用于生产
    /// （与 icondock-app update::manifest 测试的种子同源约定，互不引用）
    const TEST_SEED: [u8; 32] = *b"icondock-update-test-seed-00032!";

    fn test_seed_b64() -> String {
        b64::encode(&TEST_SEED)
    }

    fn sample_manifest() -> &'static str {
        // 字段顺序与 scripts/release-manifest.ps1 生成的格式一致
        "{\"version\":\"0.1.0\",\"url\":\"https://github.com/mengqi1436/IconDock/releases/download/v0.1.0/IconDock.exe\",\"sha256\":\"aa\",\"release_page\":\"https://github.com/mengqi1436/IconDock/releases/tag/v0.1.0\"}\n"
    }

    #[test]
    fn 测试私钥签名_共享占位公钥验不了_测试公钥验通过() {
        let raw = sample_manifest().as_bytes();
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        let signature = b64::encode(&signing_key.sign(raw).to_bytes());
        // 用测试公钥：通过
        let manifest =
            verify_and_parse(raw, &signature, &test_public_key_b64()).expect("正确签名应验签通过");
        assert_eq!(manifest.version, "0.1.0");
        assert_eq!(manifest.sha256, "aa");
        assert!(manifest.url.ends_with("/IconDock.exe"));
        assert!(manifest.release_page.ends_with("v0.1.0"));
        // 内嵌的是占位公钥（无对应私钥），同一签名必须验不过：
        // 守住"verify 用的确是 public_key.txt 里那把钥匙"这一约定
        assert!(verify_and_parse(raw, &signature, PUBLIC_KEY_B64).is_err());
    }

    #[test]
    fn 篡改清单任意字节后验签失败() {
        let raw = sample_manifest().as_bytes();
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        let signature = b64::encode(&signing_key.sign(raw).to_bytes());
        let public_key = test_public_key_b64();
        for index in 0..raw.len() {
            let mut tampered = raw.to_vec();
            tampered[index] ^= 0x01;
            assert!(
                verify_and_parse(&tampered, &signature, &public_key).is_err(),
                "篡改第 {index} 字节后验签应当失败"
            );
        }
    }

    #[test]
    fn 错误私钥的签名验不过() {
        let raw = sample_manifest().as_bytes();
        // 用另一把钥匙签（在测试种子上翻转一位派生，保证确实是不同的钥匙）
        let mut other_seed = TEST_SEED;
        other_seed[0] ^= 0xff;
        let other_key = SigningKey::from_bytes(&other_seed);
        let wrong_signature = b64::encode(&other_key.sign(raw).to_bytes());
        assert!(
            verify_and_parse(raw, &wrong_signature, &test_public_key_b64()).is_err(),
            "非配对私钥的签名必须验不过"
        );
    }

    #[test]
    fn 坏签名与坏公钥直接拒绝() {
        let raw = sample_manifest().as_bytes();
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        let signature = b64::encode(&signing_key.sign(raw).to_bytes());
        let public_key = test_public_key_b64();
        // 截断的签名（base64 长度变了，解码后不是 64 字节）
        assert!(verify_and_parse(raw, &signature[..40], &public_key).is_err());
        // 非法 base64
        assert!(verify_and_parse(raw, "!!!!", &public_key).is_err());
        // 长度不对的公钥
        assert!(verify_and_parse(raw, &signature, "Zm9vYmFy").is_err());
        // 非法 JSON（签名有效但内容解析不了）：先造一对合法的签+坏 JSON
        let bad_json = b"not json";
        let bad_signature = b64::encode(&signing_key.sign(bad_json).to_bytes());
        let error = verify_and_parse(bad_json, &bad_signature, &test_public_key_b64())
            .expect_err("非法 JSON 应当解析失败");
        assert!(
            error.contains("不是合法 JSON"),
            "错误信息应说明是 JSON 解析失败：{error}"
        );
    }

    #[test]
    fn 清单文件缺失时报错并给非零退出码() {
        let error = verify_on_disk("target/不存在/this-latest.json", &test_public_key_b64())
            .expect_err("缺文件应报错");
        assert!(
            error.contains("读清单文件") && error.contains("失败"),
            "错误信息：{error}"
        );
        assert_eq!(
            run("target/不存在/this-latest.json"),
            ExitCode::from(1),
            "缺文件时应以退出码 1 结束"
        );
    }

    #[test]
    fn 签名文件缺失时报错() {
        let dir = std::env::temp_dir().join(format!("icondock-verify-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("临时目录应能创建");
        let manifest_path = dir.join("latest.json");
        std::fs::write(&manifest_path, sample_manifest()).expect("清单应能写入");
        let error = verify_on_disk(
            manifest_path.to_str().expect("路径应为 UTF-8"),
            &test_public_key_b64(),
        )
        .expect_err("缺签名文件应报错");
        assert!(error.contains("读签名文件"), "错误信息：{error}");
        assert!(
            error.contains("cargo xtask sign"),
            "错误信息应提示先签名：{error}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 端到端_磁盘上签好的清单用共享公钥路径验证通过() {
        // 用测试私钥走 sign 侧同样的写盘 -> verify_on_disk 读盘的完整链路
        let dir = std::env::temp_dir().join(format!("icondock-verify-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("临时目录应能创建");
        let manifest_path = dir.join("latest.json");
        std::fs::write(&manifest_path, sample_manifest()).expect("清单应能写入");
        let raw = std::fs::read(&manifest_path).expect("清单应能读回");
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        let signature = b64::encode(&signing_key.sign(&raw).to_bytes());
        let sig_path = dir.join("latest.sig");
        std::fs::write(&sig_path, &signature).expect("签名应能写入");
        let manifest = verify_on_disk(
            manifest_path.to_str().expect("路径应为 UTF-8"),
            &test_public_key_b64(),
        )
        .expect("端到端验签应通过");
        assert!(manifest.url.contains("/releases/download/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 测试公钥（由固定种子派生），只用于测试
    fn test_public_key_b64() -> String {
        let signing_key = SigningKey::from_bytes(&TEST_SEED);
        b64::encode(&signing_key.verifying_key().to_bytes())
    }

    /// test_seed_b64 供将来的磁盘级联调用参考：sign 子命令读环境变量，
    /// 测试在此守住测试种子可被 base64 往返（保证它真能塞进 ICONDOCK_SIGNING_KEY）
    #[test]
    fn 测试种子能作为环境变量私钥往返() {
        let seed = crate::sign::private_key_seed(&test_seed_b64()).expect("测试种子应能解析");
        assert_eq!(seed, TEST_SEED);
    }

    #[test]
    fn 签名路径规则与_sign_子命令一致() {
        assert_eq!(
            signature_path_for("update/latest.json"),
            Path::new("update/latest.sig")
        );
        assert_eq!(signature_path_for("latest.json"), Path::new("latest.sig"));
    }
}
