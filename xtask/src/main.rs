//! 发版辅助工具：`cargo xtask <keygen | sign | verify>`，别名配在 `.cargo/config.toml` 里。

mod b64;
mod keygen;
mod rng;
mod sign;
mod verify;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") => keygen::run(),
        Some("sign") => match args.get(1) {
            Some(path) => sign::run(path),
            None => {
                eprintln!("用法：cargo xtask sign <latest.json 路径>");
                ExitCode::from(2)
            }
        },
        Some("verify") => match args.get(1) {
            Some(path) => verify::run(path),
            None => {
                eprintln!("用法：cargo xtask verify <latest.json 路径>");
                ExitCode::from(2)
            }
        },
        _ => {
            eprintln!(
                "用法：cargo xtask <keygen | sign <latest.json 路径> | verify <latest.json 路径>>"
            );
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_编码() {
        assert_eq!(hex_encode(&[0x00, 0xff, 0x10]), "00ff10");
        assert_eq!(hex_encode(&[]), "");
    }
}
