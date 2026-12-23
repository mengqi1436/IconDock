//! 搜索匹配与结果排序，严格按 `docs/DESIGN.md` 4.5 的六条规则：
//!
//! 1. 名称先规范化（转小写、去空格和标点），做子串匹配；
//! 2. 英文名称额外生成各单词的首字母缩写；
//! 3. 中文只用每个字的**首选**读音生成全拼与首字母两份索引；
//! 4. 多音字只对白名单里的字追加额外读音；
//! 5. 读音生成索引后去重；
//! 6. 查询词按与名称相同的规则规范化。
//!
//! 只取首选读音是关键：取全部读音会让 `tq` 命中"重庆银行"、`ws` 命中"微信"
//! （对抗审查 A4 的发现，见 14.1 F2）。本模块的测试把这些反例钉死。
//!
//! 取读音用 pinyin 0.10 的 `char::to_pinyin()`（首选）与 `char::to_pinyin_multi()`
//! （全部读音，仅白名单校对时用）。`plain()` 去声调，注意 ü 保持原字符，
//! 这里统一转成 `v`，与键盘输入习惯一致（如"率"的读音 lü，用户打 lv）。

use std::collections::BTreeSet;

use pinyin::ToPinyin;

use crate::library::LibraryItem;
use crate::ordering;
use crate::platform::Platform;

/// 拼音变体的组合上限。极端名称（一长串多音字）的组合数是读音数的指数，
/// 到上限就停止展开：宁可长名字的某些拼音组合搜不到，也不把内存吃爆。
const MAX_VARIANTS: usize = 4096;

/// 多音字白名单（4.5 第 4 条）：字与要**追加**的额外读音。
///
/// - 读音已去声调（`plain()` 风格），ü 写作 `v`。
/// - 首选读音来自 pinyin 词典（`char::to_pinyin()`），不在这里重复；表里只列额外的。
/// - 去声调后同形的多音字（担 dān/dàn、空 kōng/kòng、干 gān/gàn 等）追加列表为空：
///   它们留在表里是为了记录"这些字是多音字、读音已核对"，去重后不会产生额外索引，
///   也就不会误命中。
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

/// 名称规范化（4.5 第 1 条）：转小写，去掉空格和标点；ü 转成 v。
/// 查询词也用这一个函数（4.5 第 6 条）。
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .map(|c| if c == 'ü' { 'v' } else { c })
        .collect()
}

/// 一个字符用于拼音索引的读音集合。
///
/// 汉字取首选读音（4.5 第 3 条），白名单字追加额外读音（4.5 第 4 条）；
/// 非汉字（英文字母、数字）用字符本身，这样中英混合名（如"QQ邮箱"）
/// 的全拼是 `qqyouxiang`、首字母是 `qqyx`，两种查询都能命中。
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

/// 在已有前缀后面拼接每个读音，生成新的前缀集合，到 [`MAX_VARIANTS`] 为止。
fn extend_combinations(prefixes: Vec<String>, suffixes: &[String]) -> Vec<String> {
    // 已到上限就不再延伸，保留已有组合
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

/// 由读音生成全拼与首字母两份索引并去重（4.5 第 5 条）。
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
    // 用集合去重：多音字的不同读音拼出相同的串只留一份
    (full.into_iter().collect(), initials.into_iter().collect())
}

/// 英文名称的各单词首字母缩写（4.5 第 2 条）。按空白与标点切词，
/// 只收录以 ASCII 字母开头的词；名称里没有英文词时返回空。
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

/// 一个名称的全部搜索索引。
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

    /// 规范化后的名称。
    pub fn normalized(&self) -> &str {
        &self.normalized
    }

    /// 英文首字母缩写（可能为空）。
    pub fn abbreviations(&self) -> &[String] {
        &self.abbreviations
    }

    /// 全拼索引（已去重）。
    pub fn pinyin_full(&self) -> &[String] {
        &self.pinyin_full
    }

    /// 首字母索引（已去重）。
    pub fn pinyin_initials(&self) -> &[String] {
        &self.pinyin_initials
    }

    /// 查询是否命中：规范化后的查询对四份索引分别做子串匹配，任一命中即命中。
    pub fn matches(&self, query: &str) -> bool {
        let query = normalize(query);
        if query.is_empty() {
            // 空查询（例如只输入了标点）不算命中，避免整个列表都变成结果
            return false;
        }
        self.normalized.contains(&query)
            || self.abbreviations.iter().any(|a| a.contains(&query))
            || self.pinyin_full.iter().any(|f| f.contains(&query))
            || self.pinyin_initials.iter().any(|i| i.contains(&query))
    }
}

/// 构建名称索引。
pub fn build_index(name: &str) -> NameIndex {
    NameIndex::new(name)
}

/// 在应用库视图里搜索：命中的条目按"已加入分页的在前，其余按名称"排序（4.5）。
///
/// `item.in_tabs` 就是排序依据，由 [`crate::library::build_library_view`] 算好。
/// 每次调用都会重建索引；名称列表大且输入频繁时，调用方可以自行缓存
/// [`NameIndex`]。结果不截断，界面层最多显示 50 条。
pub fn search_library<'a>(
    items: &'a [LibraryItem],
    query: &str,
    platform: &dyn Platform,
) -> Vec<&'a LibraryItem> {
    let mut hits: Vec<&LibraryItem> = items
        .iter()
        .filter(|item| NameIndex::new(&item.name).matches(query))
        .collect();
    ordering::sort_pinned_first(&mut hits, |item| item.in_tabs, |item| &item.name, platform);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePlatform, FakeState};
    use crate::library::LibraryItem;
    use crate::model::{Display, Target};
    use crate::platform::LibrarySource;

    fn item(id: &str, name: &str, in_tabs: bool) -> LibraryItem {
        LibraryItem {
            id: Some(id.to_owned()),
            target: Target::Lnk {
                path: format!("C:\\{id}.lnk"),
                display: Display::default(),
            },
            name: name.to_owned(),
            source: Some(LibrarySource::UserStartMenu),
            filtered: false,
            hidden: false,
            in_tabs,
            invalid: false,
        }
    }

    #[test]
    fn normalized_name_keeps_only_lowercased_letters_and_digits() {
        assert_eq!(
            NameIndex::new("Visual Studio Code").normalized(),
            "visualstudiocode"
        );
        assert_eq!(NameIndex::new("  7-Zip ").normalized(), "7zip");
        assert_eq!(NameIndex::new("微信").normalized(), "微信");
        assert_eq!(NameIndex::new(" , . ").normalized(), "");
    }

    #[test]
    fn normalize_strips_case_spaces_and_punctuation() {
        assert_eq!(normalize("Visual Studio Code"), "visualstudiocode");
        assert_eq!(normalize("7-Zip (官方版)!"), "7zip官方版");
        assert_eq!(normalize("  WEI XIN  "), "weixin");
        assert_eq!(normalize("拼音.pinyin!"), "拼音pinyin");
        // ü 一律转 v
        assert_eq!(normalize("LÜ"), "lv");
        assert_eq!(normalize("ü"), "v");
        // 只剩标点时结果是空串
        assert_eq!(normalize("!!! ..."), "");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn abbreviations_use_word_initials() {
        let index = build_index("Visual Studio Code");
        assert_eq!(index.abbreviations(), &["vsc".to_owned()]);
        assert!(index.matches("vsc"), "vsc 应命中 Visual Studio Code");

        let index = build_index("7-Zip");
        assert_eq!(
            index.abbreviations(),
            &["z".to_owned()],
            "数字词跳过，字母词取首字母"
        );
        assert!(index.matches("7z"), "7z 应命中 7-Zip（走规范化子串）");

        // 没有英文词就没有缩写
        let index = build_index("微信");
        assert!(index.abbreviations().is_empty());

        // 中英混合：只取英文词的首字母
        let index = build_index("微信 WeChat");
        assert_eq!(index.abbreviations(), &["w".to_owned()]);
    }

    #[test]
    fn pinyin_uses_primary_reading_only() {
        let index = build_index("微信");
        assert!(
            index.pinyin_full().iter().any(|f| f == "weixin"),
            "全拼 {:?}",
            index.pinyin_full()
        );
        assert!(
            index.pinyin_initials().iter().any(|i| i == "wx"),
            "首字母 {:?}",
            index.pinyin_initials()
        );
        assert!(index.matches("weixin"));
        assert!(index.matches("wx"));
        assert!(index.matches("微信"), "中文原文走规范化子串");
        assert!(!index.matches("weixin2"), "查询比索引长，不命中");
        assert!(!index.matches("微信x"), "查询比名称长，不命中");
    }

    #[test]
    fn heteronym_whitelist_adds_extra_readings() {
        // 重：首选与白名单读音都应出现在索引里（zhong 或 chong 的首选 + 另一个）
        let index = build_index("重复");
        let has = |s: &str| index.pinyin_full().iter().any(|f| f == s);
        assert!(
            has("zhongfu"),
            "首选读音应在索引里：{:?}",
            index.pinyin_full()
        );
        assert!(
            has("chongfu"),
            "白名单读音应在索引里：{:?}",
            index.pinyin_full()
        );

        // 率：lǜ 在 plain 里是 lü，应转成 v
        let index = build_index("效率");
        assert!(
            index.pinyin_full().iter().any(|f| f.contains("lv")),
            "lü 应转成 v：{:?}",
            index.pinyin_full()
        );
        assert!(
            index.pinyin_full().iter().any(|f| f.contains("shuai")),
            "率的白名单读音应在：{:?}",
            index.pinyin_full()
        );

        // 去声调同形的字（担）不产生多余读音
        let index = build_index("负担");
        let dans: Vec<&String> = index
            .pinyin_full()
            .iter()
            .filter(|f| f.ends_with("dan"))
            .collect();
        assert_eq!(
            dans.len(),
            1,
            "担只有一个去调读音：{:?}",
            index.pinyin_full()
        );
    }

    #[test]
    fn whitelist_covers_the_spec_list_with_valid_readings() {
        // 方案 4.5 第 4 条列出的字，一个不能少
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

        // 读音格式：小写 ASCII 字母（ü 已写作 v）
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

    /// 规格里点名的误命中反例（14.1 F2）：取全部读音才会犯的错，这里必须不命中。
    #[test]
    fn wrong_heteronym_readings_do_not_match() {
        // tq：'重'只有 zhong/chong，没有 tong 读音
        let index = build_index("重庆银行");
        assert!(!index.matches("tq"), "tq 不应命中重庆银行");

        // ws：'微信'全拼 weixin、首字母 wx，都没有 ws
        let index = build_index("微信");
        assert!(!index.matches("ws"), "ws 不应命中微信");

        // bdd：'拼多多'全拼 pinduoduo、首字母 pdd，都没有 bdd
        let index = build_index("拼多多");
        assert!(!index.matches("bdd"), "bdd 不应命中拼多多");
    }

    #[test]
    fn heteronym_queries_find_names_via_extra_readings() {
        // 银行的'行'取 hang（白名单或首选），cq / zsyh 应命中
        let index = build_index("重庆银行");
        assert!(index.matches("cq"), "cq 应命中重庆银行");
        let index = build_index("招商银行");
        assert!(index.matches("zs"));
        assert!(
            index.matches("zsyh"),
            "zsyh 应命中招商银行（hang 在索引里）"
        );

        // 了解的'了'：liao 一定在索引里（首选或白名单之一）
        let index = build_index("了解");
        assert!(
            index.pinyin_full().iter().any(|f| f.contains("liao")),
            "liao 应在索引里：{:?}",
            index.pinyin_full()
        );
        assert!(index.matches("liaojie"));
    }

    #[test]
    fn english_and_mixed_names_match() {
        assert!(build_index("Visual Studio Code").matches("vsc"));
        assert!(build_index("7-Zip").matches("7z"));
        assert!(
            build_index("QQ邮箱").matches("qqyx"),
            "首字母索引 {:?}",
            build_index("QQ邮箱").pinyin_initials()
        );
        assert!(build_index("QQ邮箱").matches("qqyouxiang"));
        // 查询词也规范化：大小写、空格、标点
        assert!(build_index("Visual Studio Code").matches("VSC"));
        assert!(build_index("Visual Studio Code").matches(" V, S; C "));
    }

    #[test]
    fn empty_and_punctuation_only_queries_match_nothing() {
        let index = build_index("微信");
        assert!(!index.matches(""));
        assert!(!index.matches("!!!"));
        assert!(!index.matches("   "));
    }

    #[test]
    fn combinations_are_capped() {
        // 40 个'重'字：朴素展开是 2^40 个组合，必须被上限截断
        let name = "重".repeat(40);
        let index = build_index(&name);
        assert!(
            index.pinyin_full().len() <= MAX_VARIANTS,
            "组合数应被截断：{}",
            index.pinyin_full().len()
        );
        assert!(index.pinyin_initials().len() <= MAX_VARIANTS);
        // 截断后至少首选组合还在
        assert!(index
            .pinyin_full()
            .iter()
            .any(|f| f.starts_with("zhong") || f.starts_with("chong")));
    }

    #[test]
    fn index_dedupes_pinyin_variants() {
        // 哔哩哔哩：即使'哩'有多个读音，去重后索引也很小
        let index = build_index("哔哩哔哩");
        assert!(
            index.pinyin_full().len() <= 16,
            "去重后组合不应爆炸：{:?}",
            index.pinyin_full()
        );
        assert!(index.matches("bilibili"));
        // 首字母串以"哔= b、哩= l"开头
        assert!(
            index.pinyin_initials().iter().all(|i| i.starts_with("bl")),
            "首字母索引 {:?}",
            index.pinyin_initials()
        );
    }

    #[test]
    fn non_chinese_characters_enter_the_pinyin_index() {
        let index = build_index("abc123");
        assert!(index.pinyin_full().iter().any(|f| f == "abc123"));
        assert!(
            index.pinyin_initials().iter().any(|i| i == "abc123"),
            "非汉字的首字母就是字符本身：{:?}",
            index.pinyin_initials()
        );
        assert!(index.matches("c12"));
    }

    #[test]
    fn search_library_orders_pinned_first_then_by_name() {
        let platform = FakePlatform::new(FakeState::default());
        // 名称故意让 pinned 的按名称排在后面
        let items = vec![
            item("t-1", "zeta 工具", false),
            item("t-2", "微信", true),
            item("t-3", "alpha 微信版", false),
        ];
        let hits = search_library(&items, "wei", &platform);
        // "zeta 工具"不命中（其拼音 zetagongju 不含 wei）
        assert_eq!(
            hits.iter().map(|i| i.id.as_deref()).collect::<Vec<_>>(),
            vec![Some("t-2"), Some("t-3")]
        );
        // 两者都命中时 pinned 在前
        let hits = search_library(&items, "in", &platform);
        assert_eq!(
            hits.iter().map(|i| i.id.as_deref()).collect::<Vec<_>>(),
            vec![Some("t-2"), Some("t-3")],
            "微信(in_tabs) 排在 alpha 微信版 之前"
        );
    }

    #[test]
    fn search_library_with_no_hits_returns_empty() {
        let platform = FakePlatform::new(FakeState::default());
        let items = vec![item("t-1", "微信", true)];
        assert!(search_library(&items, "qq", &platform).is_empty());
        assert!(search_library(&[], "wei", &platform).is_empty());
    }
}
