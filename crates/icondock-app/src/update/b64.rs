//! base64 解码（RFC 4648 标准字母表，带填充）。
//! 只用解码一个功能就不额外引依赖；解出来的数据随后都要过 ed25519 验签，错了也过不去。

/// 解码 base64，忽略空白和填充符后的对齐要求：调用方会检查解码长度（公钥 32 字节、签名 64 字节）。
pub fn decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut seen_padding = false;
    for ch in input.chars() {
        // 文件末尾换行或首尾空格统一跳过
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
        // RFC 4648 标准测试向量
        let cases: [(&str, &str); 8] = [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
            ("Zm9v\n", "foo"),
        ];
        for (encoded, raw) in cases {
            assert_eq!(decode(encoded).unwrap(), raw.as_bytes(), "输入 {encoded}");
        }
    }

    #[test]
    fn 非法字符报错() {
        assert!(decode("Zm9*").is_err());
        assert!(decode("Z=m9v").is_err());
    }

    #[test]
    fn 空白与首尾换行被忽略() {
        assert_eq!(decode("  Zm9vYg==\n").unwrap(), b"foob");
    }
}
