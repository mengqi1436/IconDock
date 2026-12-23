//! base64 编解码（RFC 4648 标准字母表，带 padding）。
//!
//! 不引入 base64 crate 的原因：根 Cargo.toml 的 workspace.dependencies 没有声明它，
//! 而 icondock-app 的依赖只允许引用 workspace 已声明的条目。本模块只有解码一个函数，
//! 手写 + 测试足够；解码结果随后都要过 ed25519 验签，错误数据拦不住验签这一关。

/// 解码 base64 文本。容忍前后空白与换行；解码长度无需按 4 对齐校验（宽松处理），
/// 因为调用方随后都会做固定长度检查（公钥 32 字节、签名 64 字节）。
pub fn decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut seen_padding = false;
    for ch in input.chars() {
        // 签名文件可能带结尾换行，环境变量可能带首尾空格，统一跳过空白
        if ch.is_whitespace() {
            continue;
        }
        if ch == '=' {
            seen_padding = true;
            continue;
        }
        if seen_padding {
            return Err("base64 填充符 '=' 之后还有数据".to_string());
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return Err(format!("base64 含非法字符 {ch:?}")),
        };
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_已知向量() {
        // RFC 4648 第 10 节的测试向量
        let cases: [(&str, &str); 8] = [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
            // URL 常见的带换行形式
            ("Zm9v\n", "foo"),
        ];
        for (encoded, raw) in cases {
            assert_eq!(decode(encoded).unwrap(), raw.as_bytes(), "输入 {encoded}");
        }
    }

    #[test]
    fn 非法字符报错() {
        assert!(decode("Zm9*").is_err());
        // 填充符后还有数据
        assert!(decode("Z=m9v").is_err());
    }

    #[test]
    fn 空白与首尾换行被忽略() {
        assert_eq!(decode("  Zm9vYg==\n").unwrap(), b"foob");
    }
}
