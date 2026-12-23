//! keygen 用的随机种子：直接取操作系统的加密随机数。
//!
//! 这对密钥是整条更新链的根，种子必须不可预测。所以这里不做任何自己拼凑的熵源
//! 混合（时钟、进程号、地址这类信息对攻击者来说大多是已知或可猜的），只调用
//! 系统的加密随机数发生器（Windows 上是 ProcessPrng）。

/// 生成 32 字节的密钥种子。系统随机源不可用时返回错误，绝不退回到别的来源。
pub fn random_seed() -> Result<[u8; 32], getrandom::Error> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed)?;
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 种子是32字节且非全零() {
        let seed = random_seed().expect("系统随机源在这台机器上应当可用");
        assert_eq!(seed.len(), 32);
        assert!(seed.iter().any(|byte| *byte != 0), "全零种子不合格");
    }

    #[test]
    fn 两次调用产生不同种子() {
        let first = random_seed().expect("系统随机源应当可用");
        let second = random_seed().expect("系统随机源应当可用");
        assert_ne!(first, second, "连续两次生成的种子应当不同");
    }
}
