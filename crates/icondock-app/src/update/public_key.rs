//! 内嵌的更新签名公钥（方案 9.3：公钥编译期内嵌，私钥存 GitHub Secrets）。
//!
//! 公钥本体放在同目录的 `public_key.txt`（一行 base64），这里用 `include_str!`
//! 编译期内嵌；发布工具 xtask 用相对路径 `include_str!` 引用**同一个文件**，
//! 保证应用与发布自检永远拿同一把公钥（xtask 不能依赖本 crate，会拖进 Slint）。
//!
//! 注意：下面是占位公钥，**发布前必须替换**！步骤：
//! 1. 运行 `cargo xtask keygen`，它会打印一对 ed25519 密钥（base64）。
//! 2. 把打印出的"公钥"整串写进 `public_key.txt`（保持一行，末尾一个换行）。
//! 3. 把打印出的"私钥"存进 GitHub 仓库 Secrets 的 `ICONDOCK_SIGNING_KEY`，
//!    不要写进仓库、不要提交到任何地方。
//! 4. CI 发版时用 `cargo xtask sign <latest.json>` 生成 `latest.sig` 一起上传
//!    （更新链的完整流程见 DESIGN.md 9.3 与 9.4）。

/// ed25519 公钥，base64 编码（解码后 32 字节）。当前为占位值，验签必然失败，
/// 用于占住编译期内嵌的位置；发布前按上面的步骤替换。
///
/// `include_str!` 的内容用 `trim_ascii()` 去掉行尾换行，调用方拿到的是纯 base64 单行。
/// 不用 `trim()`：它不是 const fn，常量上下文里调不了（rustc 1.100 实测 E0015）；
/// `trim_ascii` 是 const 且足够——base64 文件里只会混入 ASCII 空白。
pub const EMBEDDED_PUBLIC_KEY_B64: &str = include_str!("public_key.txt").trim_ascii();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 占位公钥格式合法() {
        // 守住公钥文件本身的格式：始终能解码出 32 字节公钥。
        // 这样将来替换成真公钥时若贴错内容，这个测试会先失败提醒。
        // 另外 trim() 后不得再含空白：签名输入与验签输入都必须是纯 base64 单行。
        assert_eq!(EMBEDDED_PUBLIC_KEY_B64.trim(), EMBEDDED_PUBLIC_KEY_B64);
        let decoded = crate::update::b64::decode(EMBEDDED_PUBLIC_KEY_B64);
        assert_eq!(decoded.expect("公钥 base64 必须可解码").len(), 32);
    }
}
