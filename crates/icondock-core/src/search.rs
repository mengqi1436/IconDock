//! 名称搜索：规范化子串、英文单词首字母、拼音全拼与首字母匹配。
//!
//! 默认只用汉字首选读音，否则 `tq` 会误中「重庆银行」、`ws` 会误中「微信」；
//! 只有白名单里的多音字才追加读音。拼音去声调后把 `ü` 转成 `v`，方便直接打字。

use std::collections::BTreeSet;

use pinyin::ToPinyin;

/// 多音字全展开是指数增长，超上限宁可少几种组合也不能撑爆内存。
const MAX_VARIANTS: usize = 4096;

/// 多音字额外追加的读音（去声调、ü 写 v）；留空的字只是标记已核对过。
pub const HETERONYM_WHITELIST: &[(char, &[&str])] = &[
    ('重', &["chong"]),      // 重量 zhòng / 重复 chóng
    ('行', &["hang"]),       // 行走 xíng / 银行 háng
    ('长', &["zhang"]),      // 长度 cháng / 长大 zhǎng
    ('乐', &["yue"]),        // 快乐 lè / 音乐 yuè
    ('藏', &["zang"]),       // 躲藏 cáng / 西藏 zàng
    ('朝', &["zhao"]),       // 朝阳（方向）cháo / 朝阳（早晨）zhāo
    ('还', &["huan"]),       // 还有 hái / 归还 huán
    ('便', &["pian"]),       // 方便 biàn / 便宜 pián
    ('差', &["chai", "ci"]), // 差别 chā / 出差 chāi / 参差 cī
    ('传', &["zhuan"]),      // 传递 chuán / 传记 zhuàn
    ('调', &["tiao"]),       // 调查 diào / 调整 tiáo
    ('担', &[]),             // dān / dàn 去声调同形
    ('弹', &["tan"]),        // 子弹 dàn / 弹琴 tán
    ('当', &[]),             // dāng / dàng 去声调同形
    ('倒', &[]),             // dǎo / dào 去声调同形
    ('得', &["dei", "dai"]), // 获得 dé / 得跑一趟 děi / 方言 dǎi
    ('都', &["du"]),         // 都是 dōu / 首都 dū
    ('恶', &["wu"]),         // 恶劣 è / 可恶 wù
    ('分', &[]),             // fēn / fèn 去声调同形
    ('干', &[]),             // gān / gàn 去声调同形
    ('好', &[]),             // hǎo / hào 去声调同形
    ('会', &["kuai"]),       // 会议 huì / 会计 kuài
    ('假', &[]),             // jiǎ / jià 去声调同形
    ('降', &["xiang"]),      // 下降 jiàng / 投降 xiáng
    ('教', &[]),             // jiāo / jiào 去声调同形
    ('解', &["xie"]),        // 解决 jiě / 姓解 xiè
    ('尽', &[]),             // jǐn / jìn 去声调同形
    ('看', &[]),             // kān / kàn 去声调同形
    ('空', &[]),             // kōng / kòng 去声调同形
    ('了', &["liao"]),       // 完了 le / 了解 liǎo
    ('率', &["shuai"]),      // 效率 lǜ / 率领 shuài
    ('落', &["la", "lao"]),  // 落下 luò / 丢三落四 là / 落枕 lào
    ('没', &["mo"]),         // 没有 méi / 淹没 mò
    ('模', &["mu"]),         // 模型 mó / 模样 mú
    ('难', &[]),             // nán / nàn 去声调同形
    ('片', &[]),             // piàn / piān 去声调同形
    ('漂', &[]),             // piāo / piǎo / piào 去声调同形
    ('铺', &[]),             // pū / pù 去声调同形
    ('曲', &[]),             // qū / qǔ 去声调同形
    ('散', &[]),             // sǎn / sàn 去声调同形
    ('少', &[]),             // shǎo / shào 去声调同形
    ('盛', &["cheng"]),      // 盛开 shèng / 盛饭 chéng
    ('识', &["zhi"]),        // 认识 shí / 标识 zhì
];

/// 名称和查询词共用：只留字母数字并转小写，`ü` 转成 `v`。
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .map(|c| if c == 'ü' { 'v' } else { c })
        .collect()
}

// 非汉字用字符本身，中英混合名（如 QQ邮箱）的全拼和首字母才能直接拼出来。
fn readings_of(ch: char) -> Vec<String> {
    match ch.to_pinyin() {
        Some(primary) => {
            let mut readings = vec![primary.plain().replace('ü', "v")];
            if let Some((_, extra)) = HETERONYM_WHITELIST.iter().find(|(c, _)| *c == ch) {
                for reading in extra.iter() {
                    if !readings.iter().any(|r| r == reading) {
                        readings.push((*reading).to_owned());
                    }
                }
            }
            readings
        }
        None => ch.to_lowercase().map(|c| c.to_string()).collect(),
    }
}

fn extend_combinations(prefixes: Vec<String>, suffixes: &[String]) -> Vec<String> {
    if prefixes.len() >= MAX_VARIANTS {
        return prefixes;
    }
    let mut next = Vec::new();
    for prefix in &prefixes {
        for suffix in suffixes {
            if next.len() >= MAX_VARIANTS {
                return next;
            }
            let mut combined = String::with_capacity(prefix.len() + suffix.len());
            combined.push_str(prefix);
            combined.push_str(suffix);
            next.push(combined);
        }
    }
    next
}

fn build_pinyin_indexes(normalized: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut full: Vec<String> = vec![String::new()];
    let mut initials: Vec<String> = vec![String::new()];
    for ch in normalized.chars() {
        let readings = readings_of(ch);
        if readings.is_empty() {
            continue;
        }
        full = extend_combinations(full, &readings);
        let first_letters: Vec<String> = readings
            .iter()
            .map(|reading| reading.chars().next().expect("读音不会是空串").to_string())
            .collect();
        initials = extend_combinations(initials, &first_letters);
    }
    (full.into_iter().collect(), initials.into_iter().collect())
}

fn build_abbreviations(name: &str) -> Vec<String> {
    let mut abbreviation = String::new();
    for word in name.split(|c: char| !c.is_alphanumeric()) {
        if let Some(first) = word.chars().next() {
            if first.is_ascii_alphabetic() {
                abbreviation.push(first.to_ascii_lowercase());
            }
        }
    }
    if abbreviation.is_empty() {
        Vec::new()
    } else {
        vec![abbreviation]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameIndex {
    normalized: String,
    abbreviations: Vec<String>,
    pinyin_full: Vec<String>,
    pinyin_initials: Vec<String>,
}

impl NameIndex {
    pub fn new(name: &str) -> Self {
        let normalized = normalize(name);
        let abbreviations = build_abbreviations(name);
        let (pinyin_full, pinyin_initials) = build_pinyin_indexes(&normalized);
        Self {
            normalized,
            abbreviations,
            pinyin_full: pinyin_full.into_iter().collect(),
            pinyin_initials: pinyin_initials.into_iter().collect(),
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        let query = normalize(query);
        if query.is_empty() {
            // 只输入标点规范化后是空串，不能拿空串去匹配出整个列表
            return false;
        }
        self.normalized.contains(&query)
            || self.abbreviations.iter().any(|a| a.contains(&query))
            || self.pinyin_full.iter().any(|f| f.contains(&query))
            || self.pinyin_initials.iter().any(|i| i.contains(&query))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_name_keeps_only_lowercased_letters_and_digits() {
        assert_eq!(
            NameIndex::new("Visual Studio Code").normalized,
            "visualstudiocode"
        );
        assert_eq!(NameIndex::new("  7-Zip ").normalized, "7zip");
        assert_eq!(NameIndex::new("微信").normalized, "微信");
        assert_eq!(NameIndex::new(" , . ").normalized, "");
    }

    #[test]
    fn normalize_strips_case_spaces_and_punctuation() {
        assert_eq!(normalize("Visual Studio Code"), "visualstudiocode");
        assert_eq!(normalize("7-Zip (官方版)!"), "7zip官方版");
        assert_eq!(normalize("  WEI XIN  "), "weixin");
        assert_eq!(normalize("拼音.pinyin!"), "拼音pinyin");
        assert_eq!(normalize("LÜ"), "lv");
        assert_eq!(normalize("ü"), "v");
        assert_eq!(normalize("!!! ..."), "");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn abbreviations_use_word_initials() {
        let index = NameIndex::new("Visual Studio Code");
        assert_eq!(index.abbreviations, &["vsc".to_owned()]);
        assert!(index.matches("vsc"), "vsc 应命中 Visual Studio Code");

        let index = NameIndex::new("7-Zip");
        assert_eq!(
            index.abbreviations,
            &["z".to_owned()],
            "数字词跳过，字母词取首字母"
        );
        assert!(index.matches("7z"), "7z 应命中 7-Zip（走规范化子串）");

        let index = NameIndex::new("微信");
        assert!(index.abbreviations.is_empty());

        let index = NameIndex::new("微信 WeChat");
        assert_eq!(index.abbreviations, &["w".to_owned()]);
    }

    #[test]
    fn pinyin_uses_primary_reading_only() {
        let index = NameIndex::new("微信");
        assert!(
            index.pinyin_full.iter().any(|f| f == "weixin"),
            "全拼 {:?}",
            index.pinyin_full
        );
        assert!(
            index.pinyin_initials.iter().any(|i| i == "wx"),
            "首字母 {:?}",
            index.pinyin_initials
        );
        assert!(index.matches("weixin"));
        assert!(index.matches("wx"));
        assert!(index.matches("微信"), "中文原文走规范化子串");
        assert!(!index.matches("weixin2"), "查询比索引长，不命中");
        assert!(!index.matches("微信x"), "查询比名称长，不命中");
    }

    #[test]
    fn heteronym_whitelist_adds_extra_readings() {
        let index = NameIndex::new("重复");
        let has = |s: &str| index.pinyin_full.iter().any(|f| f == s);
        assert!(
            has("zhongfu"),
            "首选读音应在索引里：{:?}",
            index.pinyin_full
        );
        assert!(
            has("chongfu"),
            "白名单读音应在索引里：{:?}",
            index.pinyin_full
        );

        let index = NameIndex::new("效率");
        assert!(
            index.pinyin_full.iter().any(|f| f.contains("lv")),
            "lü 应转成 v：{:?}",
            index.pinyin_full
        );
        assert!(
            index.pinyin_full.iter().any(|f| f.contains("shuai")),
            "率的白名单读音应在：{:?}",
            index.pinyin_full
        );

        let index = NameIndex::new("负担");
        let dans: Vec<&String> = index
            .pinyin_full
            .iter()
            .filter(|f| f.ends_with("dan"))
            .collect();
        assert_eq!(dans.len(), 1, "担只有一个去调读音：{:?}", index.pinyin_full);
    }

    #[test]
    fn whitelist_covers_the_spec_list_with_valid_readings() {
        const SPEC: [char; 43] = [
            '重', '行', '长', '乐', '藏', '朝', '还', '便', '差', '传', '调', '担', '弹', '当',
            '倒', '得', '都', '恶', '分', '干', '好', '会', '假', '降', '教', '解', '尽', '看',
            '空', '了', '率', '落', '没', '模', '难', '片', '漂', '铺', '曲', '散', '少', '盛',
            '识',
        ];
        let listed: Vec<char> = HETERONYM_WHITELIST.iter().map(|(c, _)| *c).collect();
        assert_eq!(listed.len(), SPEC.len(), "白名单字数应与规格一致");
        for expected in SPEC {
            assert!(listed.contains(&expected), "白名单缺字：{expected}");
        }

        for (ch, readings) in HETERONYM_WHITELIST {
            let mut seen = std::collections::HashSet::new();
            for reading in readings.iter() {
                assert!(!reading.is_empty(), "{ch} 有空读音");
                assert!(
                    reading.bytes().all(|b| b.is_ascii_lowercase()),
                    "{ch} 的读音 {reading} 含非法字符"
                );
                assert!(seen.insert(*reading), "{ch} 的读音重复：{reading}");
            }
        }
    }

    // 防回归：汉字若取全部读音，`tq`、`ws`、`bdd` 这类拼音就会误命中。
    #[test]
    fn wrong_heteronym_readings_do_not_match() {
        let index = NameIndex::new("重庆银行");
        assert!(!index.matches("tq"), "tq 不应命中重庆银行");

        let index = NameIndex::new("微信");
        assert!(!index.matches("ws"), "ws 不应命中微信");

        let index = NameIndex::new("拼多多");
        assert!(!index.matches("bdd"), "bdd 不应命中拼多多");
    }

    #[test]
    fn heteronym_queries_find_names_via_extra_readings() {
        let index = NameIndex::new("重庆银行");
        assert!(index.matches("cq"), "cq 应命中重庆银行");
        let index = NameIndex::new("招商银行");
        assert!(index.matches("zs"));
        assert!(
            index.matches("zsyh"),
            "zsyh 应命中招商银行（hang 在索引里）"
        );

        let index = NameIndex::new("了解");
        assert!(
            index.pinyin_full.iter().any(|f| f.contains("liao")),
            "liao 应在索引里：{:?}",
            index.pinyin_full
        );
        assert!(index.matches("liaojie"));
    }

    #[test]
    fn english_and_mixed_names_match() {
        assert!(NameIndex::new("Visual Studio Code").matches("vsc"));
        assert!(NameIndex::new("7-Zip").matches("7z"));
        assert!(
            NameIndex::new("QQ邮箱").matches("qqyx"),
            "首字母索引 {:?}",
            NameIndex::new("QQ邮箱").pinyin_initials
        );
        assert!(NameIndex::new("QQ邮箱").matches("qqyouxiang"));
        assert!(NameIndex::new("Visual Studio Code").matches("VSC"));
        assert!(NameIndex::new("Visual Studio Code").matches(" V, S; C "));
    }

    #[test]
    fn empty_and_punctuation_only_queries_match_nothing() {
        let index = NameIndex::new("微信");
        assert!(!index.matches(""));
        assert!(!index.matches("!!!"));
        assert!(!index.matches("   "));
    }

    #[test]
    fn combinations_are_capped() {
        let name = "重".repeat(40);
        let index = NameIndex::new(&name);
        assert!(
            index.pinyin_full.len() <= MAX_VARIANTS,
            "组合数应被截断：{}",
            index.pinyin_full.len()
        );
        assert!(index.pinyin_initials.len() <= MAX_VARIANTS);
        assert!(index
            .pinyin_full
            .iter()
            .any(|f| f.starts_with("zhong") || f.starts_with("chong")));
    }

    #[test]
    fn index_dedupes_pinyin_variants() {
        let index = NameIndex::new("哔哩哔哩");
        assert!(
            index.pinyin_full.len() <= 16,
            "去重后组合不应爆炸：{:?}",
            index.pinyin_full
        );
        assert!(index.matches("bilibili"));
        assert!(
            index.pinyin_initials.iter().all(|i| i.starts_with("bl")),
            "首字母索引 {:?}",
            index.pinyin_initials
        );
    }

    #[test]
    fn non_chinese_characters_enter_the_pinyin_index() {
        let index = NameIndex::new("abc123");
        assert!(index.pinyin_full.iter().any(|f| f == "abc123"));
        assert!(
            index.pinyin_initials.iter().any(|i| i == "abc123"),
            "非汉字的首字母就是字符本身：{:?}",
            index.pinyin_initials
        );
        assert!(index.matches("c12"));
    }
}
