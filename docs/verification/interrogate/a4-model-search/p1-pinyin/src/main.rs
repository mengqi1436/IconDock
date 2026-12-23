// A4 探针 1：拼音搜索验证（DESIGN.md 4.5 "中文支持拼音全拼和首字母，多音字取全部读音"）
// 控制台程序，无窗口、无网络、无副作用。
use pinyin::ToPinyinMulti;
use std::collections::BTreeSet;

const NAMES: &[&str] = &[
    "微信",
    "网易云音乐",
    "阿里云盘",
    "QQ",
    "腾讯会议",
    "7-Zip",
    "Visual Studio Code",
    "WPS Office",
    "哔哩哔哩",
    "拼多多",
    "招商银行",
    "重庆银行",
];

// 单个字符的全部读音（无声调）；非汉字取原字符小写
fn char_readings(c: char) -> Vec<String> {
    match c.to_pinyin_multi() {
        Some(mp) => mp.into_iter().map(|p| p.plain().to_string()).collect(),
        None => vec![c.to_lowercase().to_string()],
    }
}

// 名称的全部拼音变体：全拼串集合 + 首字母串集合（多音字取全部读音做笛卡尔积，设上限防爆炸）
// 空白字符跳过（vs code -> vscode）
fn variants(name: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut full = vec![String::new()];
    let mut initials = vec![String::new()];
    for ch in name.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let readings = char_readings(ch);
        let mut nf = vec![];
        let mut ni = vec![];
        for r in &readings {
            let ini: String = r.chars().next().unwrap_or('?').to_string();
            for f in &full {
                if nf.len() < 4096 {
                    nf.push(format!("{}{}", f, r));
                }
            }
            for i in &initials {
                if ni.len() < 4096 {
                    ni.push(format!("{}{}", i, ini));
                }
            }
        }
        full = nf;
        initials = ni;
    }
    (full.into_iter().collect(), initials.into_iter().collect())
}

// 按 4.5 的规则匹配：原文子串（不区分大小写）+ 拼音全拼子串 + 首字母子串
fn search(q: &str) -> Vec<&'static str> {
    let ql = q.to_lowercase();
    NAMES.iter()
        .filter(|n| {
            n.to_lowercase().contains(&ql) || {
                let (full, ini) = variants(n);
                full.iter().chain(ini.iter()).any(|v| v.contains(&ql))
            }
        })
        .cloned()
        .collect()
}

fn main() {
    println!("=== A4 探针 1：拼音搜索 ===");

    // [A] 每个名称的变体规模与多音字情况
    println!("\n[A] 名称拼音变体（多音字取全部读音）:");
    for n in NAMES {
        let (full, ini) = variants(n);
        println!("  {:?}: 全拼变体 {} 个, 首字母变体 {} 个", n, full.len(), ini.len());
        if full.len() > 1 {
            let show: Vec<String> = full.iter().take(8).cloned().collect();
            println!("    全拼样例: {}", show.join(" / "));
            let showi: Vec<String> = ini.iter().take(8).cloned().collect();
            println!("    首字母样例: {}", showi.join(" / "));
        }
    }

    // [B] 重点多音字
    println!("\n[B] 多音字行为（重/行/长/乐，全部读音）:");
    for c in ['重', '行', '长', '乐'] {
        println!("  {:?}: {:?}", c, char_readings(c));
    }

    // [C] 任务指定的五个查询
    println!("\n[C] 五个查询的命中结果:");
    for q in ["wx", "wyyy", "ylyp", "zsbank", "cqbank"] {
        let hits = search(q);
        if hits.is_empty() {
            println!("  {:?}: 无命中", q);
        } else {
            println!("  {:?}: 命中 {}", q, hits.join(", "));
        }
    }

    // [D] 隔离多音字的补充查询（验证"多音字取全部读音"在首字母层是否成立）
    println!("\n[D] 补充隔离查询:");
    for q in ["cq", "zq", "cqyh", "zsyh", "zsyx", "chongqing", "zhongqing", "yinhang", "yinxing", "wyyy", "vsc", "pdd", "txhy"] {
        let hits = search(q);
        if hits.is_empty() {
            println!("  {:?}: 无命中", q);
        } else {
            println!("  {:?}: 命中 {}", q, hits.join(", "));
        }
    }

    println!("\n=== 探针 1 结束 ===");
}
