// A4 探针 5：拼音补强——str 版 API 对照（修复 ASCII 处理）+ 错误读音误命中实证
// 控制台程序，无窗口、无网络、无副作用。
use pinyin::ToPinyinMulti;
use std::collections::BTreeSet;

const NAMES: &[&str] = &[
    "微信", "网易云音乐", "阿里云盘", "QQ", "腾讯会议", "7-Zip",
    "Visual Studio Code", "WPS Office", "哔哩哔哩", "拼多多",
    "招商银行", "重庆银行",
];

// 用 str 版 API 逐字符取全部读音（str 版对非汉字返回 None -> 用原字符）
fn char_readings(ch: char) -> Vec<String> {
    match ch.to_string().as_str().to_pinyin_multi().next() {
        Some(Some(mp)) => mp.into_iter().map(|p| p.plain().to_string()).collect(),
        _ => vec![ch.to_lowercase().to_string()],
    }
}

fn variants(name: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut full = vec![String::new()];
    let mut initials = vec![String::new()];
    for ch in name.chars() {
        if ch.is_whitespace() { continue; }
        let readings = char_readings(ch);
        let mut nf = vec![];
        let mut ni = vec![];
        for r in &readings {
            let ini: String = r.chars().next().unwrap_or('?').to_string();
            for f in &full { if nf.len() < 4096 { nf.push(format!("{}{}", f, r)); } }
            for i in &initials { if ni.len() < 4096 { ni.push(format!("{}{}", i, ini)); } }
        }
        full = nf;
        initials = ni;
    }
    (full.into_iter().collect(), initials.into_iter().collect())
}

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
    println!("=== A4 探针 5：拼音补强（str 版 API + 误命中实证） ===");

    println!("\n[A] char 版与 str 版 API 对非汉字字符的行为:");
    for c in ['V', '7', '-', 'o', 'Q'] {
        let char_ver = match c.to_pinyin_multi() {
            Some(mp) => {
                let v: Vec<String> = mp.into_iter().map(|p| p.plain().to_string()).collect();
                format!("Some(空迭代器/读音={:?})", v)
            }
            None => "None".to_string(),
        };
        let str_ver = match c.to_string().as_str().to_pinyin_multi().next() {
            Some(Some(mp)) => {
                let v: Vec<String> = mp.into_iter().map(|p| p.plain().to_string()).collect();
                format!("Some({:?})", v)
            }
            Some(None) => "Some(None)".to_string(),
            None => "None".to_string(),
        };
        println!("  {:?}: char 版 = {}, str 版 = {}", c, char_ver, str_ver);
    }

    println!("\n[B] 关键字的全部读音（str 版，含重复项原样打印）:");
    for c in ['重', '行', '长', '乐', '拼', '招', '信', '哩'] {
        println!("  {:?}: {:?}", c, char_readings(c));
    }

    println!("\n[C] str 版修正后的查询命中:");
    for q in ["vsc", "qq", "7z", "7-zip", "wx", "wyyy", "ylyp", "zsbank", "cqbank"] {
        let hits = search(q);
        println!("  {:?}: {}", q, if hits.is_empty() { "无命中".into() } else { format!("命中 {}", hits.join(", ")) });
    }

    println!("\n[D] 错误读音导致的误命中实证:");
    for q in ["tq", "ws", "bdd", "qsyh", "ssyh", "weishen", "tongqing", "bdt"] {
        let hits = search(q);
        println!("  {:?}: {}", q, if hits.is_empty() { "无命中".into() } else { format!("命中 {}", hits.join(", ")) });
    }

    println!("\n[E] 变体规模复查（str 版）:");
    for n in NAMES {
        let (full, ini) = variants(n);
        println!("  {:?}: 全拼 {} 个, 首字母 {} 个", n, full.len(), ini.len());
    }

    println!("\n=== 探针 5 结束 ===");
}
