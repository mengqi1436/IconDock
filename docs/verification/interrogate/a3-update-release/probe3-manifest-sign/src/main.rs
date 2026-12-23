use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::Deserialize;
use serde::Serialize;

// 按方案 9.3 的清单内容：版本号、下载地址、SHA-256、发布页地址（签名独立存放）
#[derive(Serialize, Deserialize, Debug, Clone)]
struct Manifest {
    version: String,
    url: String,
    sha256: String,
    release_page: String,
}

// 假想下一版清单：发布方在清单里新增了 signed_at 字段
#[derive(Serialize)]
struct FutureManifest {
    version: String,
    url: String,
    sha256: String,
    release_page: String,
    signed_at: String,
}

// 固定测试种子，仅为探针复现，不用于生产
const SEED: [u8; 32] = *b"icondock-probe-a3-test-seed-32b!";

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn unb64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .expect("base64 解码失败")
}

fn sign_bytes(msg: &[u8]) -> String {
    let sk = SigningKey::from_bytes(&SEED);
    b64(&sk.sign(msg).to_bytes())
}

fn verify_bytes(msg: &[u8], sig_b64: &str) -> bool {
    let sk = SigningKey::from_bytes(&SEED);
    let vk: VerifyingKey = (&sk).into();
    let raw = unb64(sig_b64);
    if raw.len() != 64 {
        return false;
    }
    let mut arr = [0u8; 64];
    arr.copy_from_slice(&raw);
    let sig = match Signature::try_from(&arr[..]) {
        Ok(s) => s,
        Err(_) => return false,
    };
    vk.verify(msg, &sig).is_ok()
}

fn write_pair(prefix: &str, payload: &str) {
    std::fs::write(format!("{}.bytes", prefix), payload.as_bytes()).expect("写 bytes 失败");
    std::fs::write(format!("{}.sig", prefix), sign_bytes(payload.as_bytes()).as_bytes())
        .expect("写 sig 失败");
    println!("签名完成: {} 字节 -> {}.bytes / {}.sig", payload.len(), prefix, prefix);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("用法: sign <前缀> | sign-future <前缀> | verify <reserialize|raw> <bytes> <sig>");
        std::process::exit(1);
    }
    match args[1].as_str() {
        // 签名方：当前版清单，serde_json 序列化后直接签
        "sign" => {
            let m = Manifest {
                version: "1.2.0".into(),
                url: "https://github.com/mengqi1436/IconDock/releases/download/v1.2.0/IconDock-1.2.0-setup.exe".into(),
                sha256: "a".repeat(64),
                release_page: "https://github.com/mengqi1436/IconDock/releases/latest".into(),
            };
            let s = serde_json::to_string(&m).expect("序列化失败");
            println!("清单字节: {}", s);
            write_pair(&args[2], &s);
        }
        // 签名方：下一版清单（多一个 signed_at 字段），同样 serde_json 序列化后直接签
        "sign-future" => {
            let m = FutureManifest {
                version: "1.3.0".into(),
                url: "https://github.com/mengqi1436/IconDock/releases/download/v1.3.0/IconDock-1.3.0-setup.exe".into(),
                sha256: "b".repeat(64),
                release_page: "https://github.com/mengqi1436/IconDock/releases/latest".into(),
                signed_at: "2026-12-22T15:00:00Z".into(),
            };
            let s = serde_json::to_string(&m).expect("序列化失败");
            println!("清单字节: {}", s);
            write_pair(&args[2], &s);
        }
        // 验签方：reserialize = 方案路线（解析成结构体再序列化一次后验签）；raw = 对原始字节验签
        "verify" => {
            let mode = args[2].as_str();
            let bytes = std::fs::read(&args[3]).expect("读 bytes 失败");
            let sig = String::from_utf8(std::fs::read(&args[4]).expect("读 sig 失败")).expect("sig 非文本");
            println!("验签模式={} 原始字节长度={}", mode, bytes.len());
            if mode == "raw" {
                println!("原始字节验签结果: {}", verify_bytes(&bytes, &sig));
            } else {
                // serde 默认忽略未知字段
                let m: Manifest = serde_json::from_slice(&bytes).expect("反序列化失败");
                let re = serde_json::to_string(&m).expect("重序列化失败");
                println!(
                    "重序列化字节长度={} 与原始字节一致={}",
                    re.len(),
                    re.as_bytes() == bytes.as_slice()
                );
                println!("重序列化验签结果: {}", verify_bytes(re.as_bytes(), &sig));
            }
        }
        _ => {
            eprintln!("未知子命令");
            std::process::exit(1);
        }
    }
}
