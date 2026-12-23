//! 内嵌的更新签名公钥（方案 9.3：公钥编译期内嵌，私钥存 GitHub Secrets）。
//!
//! 注意：下面是占位公钥，**发布前必须替换**！
//! 步骤：
//! 1. 运行 `cargo xtask keygen`，它会打印一对 ed25519 密钥（base64）。
//! 2. 把打印出的"公钥"整串替换下面 [`EMBEDDED_PUBLIC_KEY_B64`] 的内容。
//! 3. 把打印出的"私钥"存进 GitHub 仓库 Secrets 的 `ICONDOCK_SIGNING_KEY`，
//!    不要写进仓库、不要提交到任何地方。
//! 4. CI 发版时用 `cargo xtask sign <latest.json>` 生成 `latest.sig` 一起上传
//!    （更新链的完整流程见 DESIGN.md 9.3 与 9.4）。

/// ed25519 公钥，base64 编码（解码后 32 字节）。当前为占位值，验签必然失败，
/// 用于占住编译期内嵌的位置；发布前按上面的步骤替换。
pub const EMBEDDED_PUBLIC_KEY_B64: &str = "q6urq6urq6urq6urq6urq6urq6urq6urq6urq6urq6s=";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 占位公钥格式合法() {
        // 守住占位串本身的格式：始终能解码出 32 字节公钥。
        // 这样将来替换成真公钥时若贴错内容，这个测试会先失败提醒。
        let decoded = crate::update::b64::decode(EMBEDDED_PUBLIC_KEY_B64);
        assert_eq!(decoded.expect("公钥 base64 必须可解码").len(), 32);
    }
}
