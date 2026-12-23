// A4 探针 2：数据模型往返与迁移（DESIGN.md 6.2 / 6.5）
// 纯 serde，无任何 Windows API、无窗口。全部断言在 main 里跑并打印 PASS/FAIL。
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ---------- 按 DESIGN.md 6.2 的 JSON 形状写结构体 ----------

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Layout {
    pub schema_version: u32,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub entries: HashMap<String, Entry>,
    #[serde(default)]
    pub targets: HashMap<String, Target>,
    #[serde(default)]
    pub hidden_targets: Vec<String>,
    #[serde(default)]
    pub panel: Panel,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: String,
    pub name: String,
    pub entries: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Entry {
    pub target: String,
}

// 4.3 的五类目标 + 系统工具。kind 为区分 tag。
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind")]
pub enum Target {
    #[serde(rename = "lnk")]
    Lnk { path: String, display: Display },
    #[serde(rename = "appx")]
    Appx { aumid: String, display: Display },
    #[serde(rename = "file")]
    File { path: String, display: Display },
    #[serde(rename = "folder")]
    Folder { path: String, display: Display },
    #[serde(rename = "url")]
    Url { url: String, display: Display },
    #[serde(rename = "system")]
    System { tool: String },
}

// "display 里为 null 的字段表示用默认值" —— 全字段可选，缺省即默认。
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Display {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default, rename = "run_as_admin")]
    pub run_as_admin: bool,
    #[serde(default)]
    pub args: Option<String>,
    #[serde(default, rename = "working_dir")]
    pub working_dir: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Panel {
    pub tab_bar: TabBarPos,
    pub icon_size: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPos {
    #[default]
    Top,
    Left,
}

// ---------- DESIGN.md 6.2 的 JSON 示例，原样照抄 ----------
const SAMPLE: &str = r#"{
  "schema_version": 1,
  "tabs": [
    {
      "id": "tab-7f3a",
      "name": "办公",
      "entries": ["e-001", "e-002"]
    }
  ],
  "entries": {
    "e-001": { "target": "t-9c1d" },
    "e-002": { "target": "t-4b2e" }
  },
  "targets": {
    "t-9c1d": {
      "kind": "lnk",
      "path": "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\foo.lnk",
      "display": { "name": null, "icon": null, "run_as_admin": false, "args": null, "working_dir": null }
    },
    "t-4b2e": { "kind": "appx", "aumid": "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "display": {} },
    "t-7a10": { "kind": "url", "url": "https://example.com", "display": {} },
    "t-c020": { "kind": "system", "tool": "this_pc" }
  },
  "hidden_targets": ["t-55aa"],
  "panel": { "tab_bar": "top", "icon_size": 64 }
}"#;

// ---------- 编造的 v0 旧格式（DESIGN.md 未定义 v0 形状，此为最小合理假设） ----------
// v0：无独立 entries/targets 两层，条目内联在分页里，无显示设置。
const V0_SAMPLE: &str = r#"{
  "schema_version": 0,
  "tabs": [
    {
      "id": "tab-old",
      "name": "旧版",
      "entries": [
        { "type": "lnk", "path": "C:\\old\\app.lnk" },
        { "type": "appx", "aumid": "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" }
      ]
    }
  ]
}"#;

#[derive(Deserialize, Debug)]
struct V0Layout {
    schema_version: u32,
    tabs: Vec<V0Tab>,
}

#[derive(Deserialize, Debug)]
struct V0Tab {
    id: String,
    name: String,
    entries: Vec<V0Entry>,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "type")]
enum V0Entry {
    #[serde(rename = "lnk")]
    Lnk { path: String },
    #[serde(rename = "appx")]
    Appx { aumid: String },
}

// 迁移 0 -> 1：内联条目拆成 entry + target 两层
fn migrate_0_to_1(v0: V0Layout) -> Layout {
    let mut out = Layout {
        schema_version: 1,
        tabs: vec![],
        entries: HashMap::new(),
        targets: HashMap::new(),
        hidden_targets: vec![],
        panel: Panel { tab_bar: TabBarPos::Top, icon_size: 64 },
    };
    for (ti, tab) in v0.tabs.into_iter().enumerate() {
        let mut entry_ids = vec![];
        for (ei, e) in tab.entries.into_iter().enumerate() {
            let eid = format!("e-m{}-{}", ti, ei);
            let tid = format!("t-m{}-{}", ti, ei);
            let target = match e {
                V0Entry::Lnk { path } => Target::Lnk { path, display: Display::default() },
                V0Entry::Appx { aumid } => Target::Appx { aumid, display: Display::default() },
            };
            out.targets.insert(tid.clone(), target);
            out.entries.insert(eid.clone(), Entry { target: tid });
            entry_ids.push(eid);
        }
        out.tabs.push(Tab { id: tab.id, name: tab.name, entries: entry_ids });
    }
    out
}

fn check(name: &str, cond: bool) {
    println!("  [{}] {}", if cond { "PASS" } else { "FAIL" }, name);
    if !cond {
        std::process::exit(1);
    }
}

fn main() {
    println!("=== A4 探针 2：数据模型往返与迁移 ===");

    // 1) DESIGN.md 6.2 的 JSON 原样反序列化
    println!("\n[1] 6.2 JSON 原样反序列化:");
    let parsed: Result<Layout, _> = serde_json::from_str(SAMPLE);
    let layout = match parsed {
        Ok(l) => {
            println!("  成功。tabs={} entries={} targets={} hidden_targets={:?}",
                l.tabs.len(), l.entries.len(), l.targets.len(), l.hidden_targets);
            l
        }
        Err(e) => {
            println!("  失败: {}", e);
            println!("  [FAIL] 方案 6.2 的 JSON 与其 serde 结构不兼容");
            std::process::exit(1);
        }
    };
    // display: {} 与显式 null 两种写法都能进来
    check("appx 的 display:{} 反序列化为全默认", layout.targets["t-4b2e"] ==
        Target::Appx { aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(), display: Display::default() });
    check("system 变体无 display 字段也能反序列化", layout.targets["t-c020"] == Target::System { tool: "this_pc".into() });

    // 2) 悬空引用观察：hidden_targets 指向不存在的 target
    println!("\n[2] 悬空引用观察:");
    let dangling = &layout.hidden_targets;
    let missing: Vec<&String> = dangling.iter().filter(|t| !layout.targets.contains_key(*t)).collect();
    println!("  hidden_targets={:?}，其中不在 targets 里的: {:?}", dangling, missing);
    println!("  （6.2 正文未解释 hidden_targets 的语义，示例即含悬空 ID）");

    // 3) 修改：条目移分页 + 同一目标两个分页 + 改显示名 + 管理员运行
    println!("\n[3] 修改后往返:");
    let mut l2 = layout.clone();
    l2.tabs.push(Tab { id: "tab-9f2b".into(), name: "常用".into(), entries: vec![] });
    // 把 e-002（计算器 appx）移到新分页
    let tab1 = l2.tabs.iter_mut().find(|t| t.id == "tab-7f3a").unwrap();
    tab1.entries.retain(|e| e != "e-002");
    let tab2 = l2.tabs.iter_mut().find(|t| t.id == "tab-9f2b").unwrap();
    tab2.entries.push("e-002".into());
    // e-003 也指向 t-9c1d：同一目标出现在两个分页
    l2.entries.insert("e-003".into(), Entry { target: "t-9c1d".into() });
    tab2.entries.push("e-003".into());
    // 给 t-9c1d 改显示名并打开以管理员身份运行
    if let Target::Lnk { display, .. } = l2.targets.get_mut("t-9c1d").unwrap() {
        display.name = Some("微信办公版".into());
        display.run_as_admin = true;
    }
    let json2 = serde_json::to_string_pretty(&l2).unwrap();
    std::fs::write("roundtrip.json", &json2).unwrap();
    let l3: Layout = serde_json::from_str(&json2).unwrap();
    check("序列化 -> 反序列化对象相等（信息不丢）", l3 == l2);
    // 逐项核对
    let refs_t9 = l3.tabs.iter().filter(|t| t.entries.iter().any(|e| l3.entries[e].target == "t-9c1d")).count();
    check("同一目标 t-9c1d 出现在两个分页", refs_t9 == 2);
    match &l3.targets["t-9c1d"] {
        Target::Lnk { display, .. } => {
            check("display.name 保留为 Some(微信办公版)", display.name.as_deref() == Some("微信办公版"));
            check("run_as_admin 保留为 true", display.run_as_admin);
        }
        _ => check("t-9c1d 应为 lnk", false),
    }
    check("e-002 移到 tab-9f2b 后不再在 tab-7f3a",
        !l3.tabs.iter().find(|t| t.id == "tab-7f3a").unwrap().entries.contains(&"e-002".to_string()));

    // 4) 显示设置跟随目标（改一处，两个分页都生效）
    let mut l4 = l3.clone();
    if let Target::Lnk { display, .. } = l4.targets.get_mut("t-9c1d").unwrap() {
        display.name = Some("再改名".into());
    }
    let affected: usize = l4.tabs.iter()
        .filter(|t| t.entries.iter().any(|e| l4.entries[e].target == "t-9c1d"))
        .count();
    check("改 target.display 一处，引用它的 2 个分页同时生效", affected == 2);

    // 5) schema_version = 0 迁移到 1
    println!("\n[5] v0 -> v1 迁移:");
    let v0: V0Layout = serde_json::from_str(V0_SAMPLE).unwrap();
    println!("  v0 反序列化成功：{} 个分页", v0.tabs.len());
    let m = migrate_0_to_1(v0);
    check("迁移后 schema_version=1", m.schema_version == 1);
    check("迁移后 entries=2 targets=2", m.entries.len() == 2 && m.targets.len() == 2);
    let ok_kind = matches!(&m.targets["t-m0-0"], Target::Lnk { path, .. } if path == "C:\\old\\app.lnk")
        && matches!(&m.targets["t-m0-1"], Target::Appx { aumid, .. } if aumid == "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
    check("迁移后 kind 与路径保留", ok_kind);
    // 迁移产物再走一次 v1 往返
    let mj = serde_json::to_string(&m).unwrap();
    let m2: Layout = serde_json::from_str(&mj).unwrap();
    check("迁移产物 v1 往返不丢", m2 == m);

    println!("\n=== 探针 2 结束（全部 PASS 即模型可表达所列语义） ===");
}
