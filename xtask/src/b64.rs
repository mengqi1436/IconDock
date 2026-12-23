//! base64 编解码（RFC 4648 标准字母表，带 padding）。
//!
//! 不引入 base64 crate：根 Cargo.toml 的 workspace.dependencies 没有声明它，
//! 自写 + 测试足够（keygen 打印密钥、sign 读写签名都用它）。

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 编码为标准 base64（带 padding）。
pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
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

/// 解码 base64 文本。容忍前后空白与换行；解码长度不做 4 对齐强校验（宽松处理），
/// 调用方随后都会做固定长度检查（私钥 32 字节、签名 64 字节）。
pub fn decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut seen_padding = false;
    for ch in input.chars() {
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
    fn rfc4648_编码已知向量() {
        // RFC 4648 第 10 节的测试向量
        let cases: [(&[u8], &str); 7] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (raw, encoded) in cases {
            assert_eq!(encode(raw), encoded, "输入 {raw:?}");
        }
    }

    #[test]
    fn rfc4648_解码已知向量() {
        let cases: [(&str, &[u8]); 7] = [
            ("", b""),
            ("Zg==", b"f"),
            ("Zm8=", b"fo"),
            ("Zm9v", b"foo"),
            ("Zm9vYg==", b"foob"),
            ("Zm9vYmE=", b"fooba"),
            ("Zm9vYmFy", b"foobar"),
        ];
        for (encoded, raw) in cases {
            assert_eq!(decode(encoded).unwrap(), raw, "输入 {encoded}");
        }
    }

    #[test]
    fn 编解码互逆() {
        // 覆盖 1~40 字节各种长度（含 3 对齐与非对齐、空输入）
        for len in 0..40usize {
            let data: Vec<u8> = (0..len as u8)
                .map(|byte| byte.wrapping_mul(37).wrapping_add(11))
                .collect();
            let roundtrip = decode(&encode(&data)).expect("应能解码");
            assert_eq!(roundtrip, data, "长度 {len} 往返不一致");
        }
    }

    #[test]
    fn 非法字符与填充后数据报错() {
        assert!(decode("Zm9*").is_err());
        assert!(decode("Z=m9v").is_err());
    }

    #[test]
    fn 空白与换行被忽略() {
        assert_eq!(decode("  Zm9vYg==\n").unwrap(), b"foob");
    }
}
