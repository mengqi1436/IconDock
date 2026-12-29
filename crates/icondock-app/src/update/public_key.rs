//! 编译期内嵌的更新验签公钥。
//!
//! 公钥在同目录 `public_key.txt`，这里用 `include_str!` 读入；发布工具 xtask 也直接
//! 引用同一个文件，保证软件和发版签名用的是同一把公钥。
//!
//! 配对私钥只存在 GitHub Secrets 的 `ICONDOCK_SIGNING_KEY`，绝不能写进仓库。换钥步骤：
//! 1. 跑 `cargo xtask keygen` 生成一对 ed25519 密钥；
//! 2. 把公钥整串写进 `public_key.txt`（保持单行，末尾一个换行）；
//! 3. 把私钥更新到 GitHub Secrets 的 `ICONDOCK_SIGNING_KEY`；
//! 4. CI 发版用 `cargo xtask sign <latest.json>` 生成 `latest.sig` 一起上传。

/// base64 编码的 ed25519 公钥（32 字节），与 GitHub Secrets 里的 `ICONDOCK_SIGNING_KEY` 私钥配对。
/// 用 `trim_ascii()` 去掉末尾换行：它是 const fn 能用在常量里，`trim()` 在常量上下文编译不过。
pub const EMBEDDED_PUBLIC_KEY_B64: &str = include_str!("public_key.txt").trim_ascii();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 公钥格式合法() {
        // 公钥文件必须是不含多余空白的纯 base64 且解码出 32 字节，换钥贴错内容在这里直接报错
        assert_eq!(EMBEDDED_PUBLIC_KEY_B64.trim(), EMBEDDED_PUBLIC_KEY_B64);
        let decoded = crate::update::b64::decode(EMBEDDED_PUBLIC_KEY_B64);
        assert_eq!(decoded.expect("公钥 base64 必须可解码").len(), 32);
    }
}
