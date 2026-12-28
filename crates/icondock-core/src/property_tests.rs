//! 零依赖固定种子属性测试与隐藏不变量反例回归。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::fake::{FakePlatform, FakeState};
use crate::layout_ops::*;
use crate::library::{build_library_view, build_library_view_with, LibraryInput};
use crate::model::{
    Display, Entry, IdGenerator, Layout, Settings, SystemTool, Tab, Target, LATEST_SCHEMA_VERSION,
};
use crate::platform::{LibrarySource, Platform, ScannedTarget};
use crate::search::{normalize, NameIndex};

/// 固定种子 xorshift64*：任何一步输出只由种子与调用次序决定。
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())].clone()
    }
}

fn lnk(path: &str) -> Target {
    Target::Lnk {
        path: path.into(),
        display: Display::default(),
        resolved: None,
    }
}

fn target_pool() -> Vec<Target> {
    vec![
        Target::Lnk {
            path: r"C:\Apps\A.lnk".into(),
            display: Display::default(),
            resolved: Some(crate::model::ResolvedShortcut {
                path: r"D:\real\a.exe".into(),
                args: Some("-x".into()),
                working_dir: None,
            }),
        },
        lnk("c:/apps/a.LNK"), // 与首项同身份键、路径写法不同
        Target::Lnk {
            path: r"C:\Apps\B.lnk".into(),
            display: Display {
                name: Some("乙工具".into()),
                run_as_admin: true,
                ..Display::default()
            },
            resolved: None,
        },
        Target::Folder {
            path: r"C:\Apps".into(),
            display: Display::default(),
        },
        Target::File {
            path: r"C:\Apps\run.exe".into(),
            display: Display::default(),
        },
        Target::Appx {
            aumid: "Contoso.App_123!App".into(),
            display: Display::default(),
        },
        Target::Url {
            url: "https://example.com/x".into(),
            display: Display::default(),
        },
        Target::System {
            tool: SystemTool::ThisPc,
        },
    ]
}

fn sorted_keys<V>(map: &HashMap<String, V>) -> Vec<String> {
    let mut keys: Vec<String> = map.keys().cloned().collect();
    keys.sort();
    keys
}

fn pick_or_ghost(rng: &mut Rng, ids: &[String], ghost: &str) -> String {
    if !ids.is_empty() && rng.below(5) < 4 {
        rng.pick(ids)
    } else {
        ghost.into()
    }
}

/// 要求 1：200 组种子 × 60 步真实 layout_ops 随机序列，每步断言不变量且同种子双跑结果一致。
#[test]
fn layout_ops_200_seeds_random_sequences_and_replay() {
    let mut total_err = 0usize;
    for seed in 1..=200u64 {
        let (first, errs) = run_layout_sequence(seed);
        let (second, _) = run_layout_sequence(seed);
        assert_eq!(first, second, "种子 {seed} 两次运行结果不一致（不可复现）");
        assert!(errs >= 3, "种子 {seed} 的 Err 覆盖过少：{errs}");
        total_err += errs;
    }
    assert!(total_err > 2000, "200 组种子总 Err 覆盖不足：{total_err}");
}

fn run_layout_sequence(seed: u64) -> (Layout, usize) {
    let platform = FakePlatform::new(FakeState::default());
    let pool = target_pool();
    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(seed as u16);
    let mut rng = Rng::new(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut scanned_names = HashMap::new();
    let mut expected_tabs = 0usize;
    let mut err_count = 0usize;

    // 固定预热：每个种子必踩「系统工具无显示设置」分支，且开局有一个用户分页
    let warm_a = create_tab(&mut layout, &mut ids);
    expected_tabs += 1;
    let warm_sys = add_target_to_tab(&mut layout, &warm_a, &pool[7], &mut ids).unwrap();
    let warm_tid = layout.entries[&warm_sys].target.clone();
    let warm_before = layout.clone();
    assert_eq!(
        update_target_display(&mut layout, &warm_tid, Display::default()),
        Err(LayoutError::SystemToolDisplay)
    );
    assert_eq!(layout, warm_before, "SystemToolDisplay 错误不得改动布局");

    for step in 0..60 {
        let before = layout.clone();
        let tab_ids: Vec<String> = layout.tabs.iter().map(|t| t.id.clone()).collect();
        let entry_ids = sorted_keys(&layout.entries);
        let target_ids = sorted_keys(&layout.targets);
        let choice = [0usize, 1, 3, 8, 99, usize::MAX];
        let to_index = choice[rng.below(choice.len())];
        let tab = pick_or_ghost(&mut rng, &tab_ids, "tab-ghost");
        let entry = pick_or_ghost(&mut rng, &entry_ids, "e-ghost");

        let res: Result<(), LayoutError> = match rng.below(13) {
            0 => {
                let id = create_tab(&mut layout, &mut ids);
                expected_tabs += 1;
                let name = &layout.find_tab(&id).unwrap().name;
                assert!(
                    !layout.tabs.iter().any(|t| t.id != id && &t.name == name),
                    "create_tab 名不重"
                );
                Ok(())
            }
            1 => {
                let name = rng.pick(&["新分页".into(), "重名".into(), "工作".into()]);
                rename_tab(&mut layout, &tab, name) // 契约允许 rename 成重名
            }
            2 => match delete_tab(&mut layout, &tab) {
                Ok(()) => {
                    expected_tabs -= 1;
                    Ok(())
                }
                Err(e) => Err(e),
            },
            3 => move_tab(&mut layout, &tab, to_index).map(|()| {
                assert_eq!(layout.tabs.len(), tab_ids.len(), "move_tab 后总数不变");
                let now: Vec<&String> = layout
                    .tabs
                    .iter()
                    .map(|t| &t.id)
                    .filter(|x| x.as_str() != tab)
                    .collect();
                let old: Vec<&String> = tab_ids.iter().filter(|x| x.as_str() != tab).collect();
                assert_eq!(now, old, "move_tab 后其余分页相对顺序不变");
                let mut a: Vec<String> = layout.tabs.iter().map(|t| t.id.clone()).collect();
                let mut b = tab_ids.clone();
                a.sort();
                b.sort();
                assert_eq!(a, b, "move_tab 后元素集合不变");
            }),
            4 => {
                let t = rng.pick(&pool);
                add_target_to_tab(&mut layout, &tab, &t, &mut ids).map(|_| ())
            }
            5 => move_entry(&mut layout, &entry, &tab, to_index),
            6 => remove_entry(&mut layout, &entry),
            7 => {
                if rng.below(2) == 0 {
                    let key = rng.pick(&pool).identity_key();
                    scanned_names.insert(key, rng.pick(&["甲", "乙", "a", "B"]).into());
                }
                let old_entries = layout
                    .find_tab(&tab)
                    .map(|t| t.entries.clone())
                    .unwrap_or_default();
                sort_tab_by_name(&mut layout, &tab, &scanned_names, &platform).map(|()| {
                    let now = &layout.find_tab(&tab).unwrap().entries;
                    let mut a = old_entries.clone();
                    a.sort();
                    let mut b = now.clone();
                    b.sort();
                    assert_eq!(a, b, "排序不得增删条目");
                    let name_of = |eid: &str| {
                        let t = &layout.targets[&layout.entries[eid].target];
                        t.display_name(scanned_names.get(&t.identity_key()).map(String::as_str))
                    };
                    for pair in now.windows(2) {
                        let (na, nb) = (name_of(&pair[0]), name_of(&pair[1]));
                        assert_ne!(
                            platform.compare_names(&na, &nb),
                            std::cmp::Ordering::Greater
                        );
                        if na == nb {
                            let pos =
                                |eid: &str| old_entries.iter().position(|x| x == eid).unwrap();
                            assert!(pos(&pair[0]) < pos(&pair[1]), "同名条目须保持原相对顺序");
                        }
                    }
                })
            }
            8 => {
                let tid = pick_or_ghost(&mut rng, &target_ids, "t-ghost");
                let is_sys = layout
                    .targets
                    .get(&tid)
                    .is_some_and(|t| matches!(t, Target::System { .. }));
                let d = Display {
                    name: Some(format!("改名{step}")),
                    run_as_admin: rng.below(2) == 0,
                    ..Display::default()
                };
                let r = update_target_display(&mut layout, &tid, d);
                if is_sys {
                    assert_eq!(r, Err(LayoutError::SystemToolDisplay));
                }
                r
            }
            9 => {
                let t = rng.pick(&pool);
                relocate_entry(&mut layout, &entry, &t, &mut ids)
            }
            10 => {
                let t_id = pick_or_ghost(&mut rng, &target_ids, "t-ghost");
                hide_target(&mut layout, &t_id);
                hide_target(&mut layout, &t_id);
                assert_eq!(
                    layout.hidden_targets.iter().filter(|x| **x == t_id).count(),
                    1,
                    "hide 幂等不重复"
                );
                Ok(())
            }
            11 => {
                let tid = pick_or_ghost(&mut rng, &target_ids, "t-ghost");
                unhide_target(&mut layout, &tid);
                assert!(!layout.hidden_targets.contains(&tid));
                Ok(())
            }
            _ => {
                let report = prune_orphans(&mut layout);
                assert_eq!(report.entries, before.entries.len() - layout.entries.len());
                assert_eq!(report.targets, before.targets.len() - layout.targets.len());
                let after = layout.clone();
                assert_eq!(
                    prune_orphans(&mut layout),
                    PruneReport::default(),
                    "prune 须幂等"
                );
                assert_eq!(layout, after);
                Ok(())
            }
        };

        if res.is_err() {
            err_count += 1;
            assert_eq!(layout, before, "第 {step} 步返回 Err 却改动了布局");
        }
        assert_eq!(
            layout.tabs.len(),
            expected_tabs,
            "分页数 = 创建数 - 删除成功数"
        );
        let ids_set: HashSet<&str> = layout.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids_set.len(), layout.tabs.len(), "分页 ID 两两不同");
        let refs: Vec<&str> = layout
            .tabs
            .iter()
            .flat_map(|t| t.entries.iter().map(String::as_str))
            .collect();
        let ref_set: HashSet<&str> = refs.iter().copied().collect();
        assert_eq!(
            refs.len(),
            ref_set.len(),
            "同一 entry 不得跨页重复或页内重复"
        );
        assert_eq!(
            ref_set,
            layout.entries.keys().map(String::as_str).collect(),
            "entries 键集 == 各页引用并集"
        );
        assert!(
            layout
                .entries
                .values()
                .all(|e| layout.targets.contains_key(&e.target)),
            "entry.target 不得悬空"
        );
        let keys: HashSet<String> = layout.targets.values().map(Target::identity_key).collect();
        assert_eq!(
            keys.len(),
            layout.targets.len(),
            "targets 内身份键唯一（不分裂 ID）"
        );
    }
    (layout, err_count)
}

#[test]
fn 同一目标改名或路径写法不同仍复用同一目标id() {
    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(7);
    let t1 = create_tab(&mut layout, &mut ids);
    let t2 = create_tab(&mut layout, &mut ids);
    let a = lnk(r"C:\Apps\Tool.lnk");
    let e1 = add_target_to_tab(&mut layout, &t1, &a, &mut ids).unwrap();
    let tid = layout.entries[&e1].target.clone();
    update_target_display(
        &mut layout,
        &tid,
        Display {
            name: Some("我的工具".into()),
            ..Display::default()
        },
    )
    .unwrap();
    add_target_to_tab(&mut layout, &t2, &a, &mut ids).unwrap();
    add_target_to_tab(&mut layout, &t2, &lnk("c:/apps/tool.LNK"), &mut ids).unwrap();
    assert_eq!(
        layout.targets.len(),
        1,
        "同一目标在 layout.targets 里只能有一个 ID"
    );
    assert_eq!(
        layout.entries.values().filter(|e| e.target == tid).count(),
        3
    );
}

#[test]
fn 改过显示设置的已入库目标在应用库视图里只有一条且继承设置() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tool.exe");
    std::fs::write(&file, b"").unwrap();
    let path = file.to_string_lossy().into_owned();
    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(8);
    let tab = create_tab(&mut layout, &mut ids);
    let target = Target::File {
        path: path.clone(),
        display: Display {
            name: Some("自定义名".into()),
            run_as_admin: true,
            ..Display::default()
        },
    };
    let entry = add_target_to_tab(&mut layout, &tab, &target, &mut ids).unwrap();
    let tid = layout.entries[&entry].target.clone();
    hide_target(&mut layout, &tid);
    let scan = vec![ScannedTarget {
        target: Target::File {
            path: path.to_lowercase().replace('\\', "/"),
            display: Display::default(),
        },
        name: "原始扫描名".into(),
        source: LibrarySource::UserStartMenu,
    }];
    let platform = FakePlatform::new(FakeState::default());
    let items = build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: true,
    });
    let key = target.identity_key();
    let matched: Vec<_> = items
        .iter()
        .filter(|i| i.target.identity_key() == key)
        .collect();
    assert_eq!(matched.len(), 1, "同一目标在应用库视图里只能出现一次");
    let item = matched[0];
    assert_eq!(item.id.as_deref(), Some(tid.as_str()));
    assert!(item.in_tabs && item.hidden);
    assert_eq!(
        item.name, "自定义名",
        "已入库目标应继承布局里的自定义显示名"
    );
    assert!(item.target.display().unwrap().run_as_admin);

    // 布局被手改 JSON 塞入同身份不同 ID（scan 为空也须只留最小 ID 一条）
    let mut multi = layout.clone();
    multi.targets.insert("t-dup-copy".into(), target.clone());
    let empty_items = build_library_view_with(
        &LibraryInput {
            platform: &platform,
            layout: &multi,
            scan: &[],
            filter_enabled: true,
        },
        &|_| Some(false),
    );
    assert_eq!(
        empty_items.len(),
        1,
        "同身份多 ID 的布局目标在视图里只出一条"
    );
    assert_eq!(empty_items[0].id.as_deref(), Some(tid.as_str()));
}

/// 属性 1（I05/I06）：identity_key 对 display/resolved/大小写/斜杠/空白免疫、跨类型隔离；视图按身份合并。
#[test]
fn identity_key_and_library_view_merge_properties() {
    let mut rng = Rng::new(0xA11CE);
    let platform = FakePlatform::new(FakeState::default());
    let pool = target_pool();
    for base in &pool {
        let mut variant = base.clone();
        match &mut variant {
            Target::Lnk {
                path,
                display,
                resolved,
            } => {
                *path = format!("  {}  ", path.to_uppercase().replace('\\', "/"));
                *display = Display {
                    name: Some("变体名".into()),
                    run_as_admin: true,
                    ..Display::default()
                };
                *resolved = None;
            }
            Target::Appx { aumid, display }
            | Target::Url {
                url: aumid,
                display,
            } => {
                *aumid = format!("  {} ", aumid.to_uppercase());
                display.name = Some("变体名".into());
            }
            Target::Folder { path, display } | Target::File { path, display } => {
                *path = format!(" {}", path.to_uppercase().replace('\\', "/"));
                display.name = Some("变体名".into());
            }
            Target::System { .. } => {}
        }
        assert_eq!(
            base.identity_key(),
            variant.identity_key(),
            "身份键不随写法/display/resolved 变"
        );
    }
    let t = "Ab C";
    let six = [
        lnk(t),
        Target::File {
            path: t.into(),
            display: Default::default(),
        },
        Target::Folder {
            path: t.into(),
            display: Default::default(),
        },
        Target::Appx {
            aumid: t.into(),
            display: Default::default(),
        },
        Target::Url {
            url: t.into(),
            display: Default::default(),
        },
        Target::System {
            tool: SystemTool::ThisPc,
        },
    ];
    assert_eq!(
        six.iter()
            .map(Target::identity_key)
            .collect::<HashSet<_>>()
            .len(),
        6,
        "六类型同内容身份键各异"
    );
    let mut no_res = pool[0].clone();
    if let Target::Lnk { resolved, .. } = &mut no_res {
        *resolved = None;
    }
    assert_eq!(pool[0], no_res, "Lnk 的 Eq 忽略 resolved 快照");
    assert_ne!(
        pool[0], pool[1],
        "Target 的 == 仍区分 display 与路径写法（身份匹配用 identity_key）"
    );

    for _ in 0..80 {
        let mut layout = Layout::default();
        let mut ids = IdGenerator::with_seed(99);
        let mut scan = Vec::new();
        let tabs: Vec<String> = (0..rng.below(4))
            .map(|_| create_tab(&mut layout, &mut ids))
            .collect();
        for _ in 0..rng.below(12) {
            let mut t = rng.pick(&pool);
            if let Some(d) = t.display_mut() {
                d.name = if rng.below(2) == 0 {
                    Some(format!("自定义{}", rng.below(5)))
                } else {
                    None
                };
            }
            match rng.below(3) {
                0 => {
                    let id = format!("t-manual-{:02}", rng.below(30));
                    layout.targets.entry(id).or_insert(t.clone());
                }
                1 if !tabs.is_empty() => {
                    let tab = rng.pick(&tabs);
                    add_target_to_tab(&mut layout, &tab, &t, &mut ids).unwrap();
                }
                _ => {}
            }
            if rng.below(2) == 0 {
                scan.push(ScannedTarget {
                    target: t,
                    name: "扫描名".into(),
                    source: LibrarySource::UserStartMenu,
                });
            }
        }
        let items = build_library_view_with(
            &LibraryInput {
                platform: &platform,
                layout: &layout,
                scan: &scan,
                filter_enabled: true,
            },
            &|_| Some(false),
        );
        let mut by_key: BTreeMap<String, Vec<&String>> = BTreeMap::new();
        for (id, target) in &layout.targets {
            by_key.entry(target.identity_key()).or_default().push(id);
        }
        let mut expected: HashSet<String> =
            layout.targets.values().map(Target::identity_key).collect();
        expected.extend(scan.iter().map(|s| s.target.identity_key()));
        assert_eq!(items.len(), expected.len(), "每个身份键在视图里至多一条");
        assert_eq!(
            items
                .iter()
                .map(|i| i.target.identity_key())
                .collect::<HashSet<_>>(),
            expected
        );
        for item in &items {
            let key = item.target.identity_key();
            if let Some(ids) = by_key.get(&key) {
                let min_id = ids.iter().min().unwrap().as_str();
                assert_eq!(
                    item.id.as_deref(),
                    Some(min_id),
                    "同身份多 ID 继承最小目标 ID"
                );
                assert_eq!(item.hidden, layout.is_target_hidden(min_id));
                assert_eq!(item.in_tabs, layout.is_target_in_tabs(min_id));
                assert_eq!(
                    item.target.display(),
                    layout.targets[min_id].display(),
                    "视图 item 继承布局 display"
                );
            } else {
                assert_eq!(item.id, None);
            }
        }
    }
}

#[test]
fn 重复工具列表载入去重且move_tool返回真实变化() {
    let mut settings = Settings {
        enabled_tools: vec![SystemTool::ThisPc, SystemTool::ThisPc, SystemTool::Settings],
        ..Settings::default()
    };
    assert!(
        !settings.move_tool(SystemTool::ThisPc, 1),
        "顺序未变化不应返回 true"
    );
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    value["enabled_tools"] = serde_json::json!(["this_pc", "this_pc", "run", "this_pc", "run"]);
    let loaded: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(
        loaded.enabled_tools,
        vec![SystemTool::ThisPc, SystemTool::Run]
    );
}

/// 属性 2（I07/I08）：enabled_tools 无重复、新勾选排末尾、move_tool 返回值 == 实际顺序变化。
#[test]
fn settings_tool_sequences_match_reference_model() {
    let mut rng = Rng::new(0x70015);
    for _ in 0..20 {
        let mut settings = Settings {
            enabled_tools: SystemTool::ALL
                .into_iter()
                .filter(|_| rng.below(2) == 0)
                .collect(),
            ..Settings::default()
        };
        let mut model = settings.enabled_tools.clone();
        for _ in 0..500 {
            let tool = rng.pick(&SystemTool::ALL);
            let before = model.clone();
            if rng.below(2) == 0 {
                let on = rng.below(2) == 0;
                settings.set_tool_enabled(tool, on);
                if on {
                    if !model.contains(&tool) {
                        model.push(tool);
                        assert_eq!(settings.enabled_tools.last(), Some(&tool), "新勾选排末尾");
                    }
                } else {
                    model.retain(|t| *t != tool);
                }
            } else {
                let to = [0usize, 1, 7, 14, 15, 99, usize::MAX][rng.below(7)];
                let changed = settings.move_tool(tool, to);
                if let Some(from) = model.iter().position(|t| *t == tool) {
                    model.remove(from);
                    model.insert(to.min(model.len()), tool);
                }
                assert_eq!(
                    changed,
                    before != model,
                    "move_tool 返回值须等于实际是否变化"
                );
            }
            assert_eq!(settings.enabled_tools, model);
            assert_eq!(
                settings.enabled_tools.len(),
                settings.enabled_tools.iter().collect::<HashSet<_>>().len()
            );
            for t in SystemTool::ALL {
                assert_eq!(settings.is_tool_enabled(t), model.contains(&t));
            }
        }
        for t in SystemTool::ALL {
            settings.set_tool_enabled(t, false);
        }
        assert!(settings.enabled_tools.is_empty());
    }
}

/// 属性 3（I10/I11）：脏 Layout 下 prune 幂等与引用契约、import_bundle 闭合与往返相等。
#[test]
fn prune_and_import_bundle_properties() {
    let mut rng = Rng::new(0x1F0B);
    let pool = target_pool();
    for _ in 0..60 {
        let mut layout = Layout::default();
        for i in 0..8 {
            layout
                .targets
                .insert(format!("t{i}"), pool[i % pool.len()].clone());
        }
        for i in 0..12 {
            layout.entries.insert(
                format!("e{i}"),
                Entry {
                    target: format!("t{}", rng.below(8)),
                },
            );
        }
        let mut e_ids = sorted_keys(&layout.entries);
        e_ids.extend(["e-dangling-1".into(), "e-dangling-2".into()]);
        for tab_i in 0..rng.below(5) {
            layout.tabs.push(Tab {
                id: format!("tab-{tab_i}"),
                name: format!("页{tab_i}"),
                entries: (0..rng.below(6)).map(|_| rng.pick(&e_ids)).collect(),
            });
        }
        for _ in 0..6 {
            let h = if rng.below(4) > 0 {
                format!("t{}", rng.below(8))
            } else {
                "t-ghost-hidden".into()
            };
            layout.hidden_targets.push(h);
        }

        // import_bundle：页 ID 唯一、entry 引用闭合且无共享、身份键合并、hidden 去重、往返相等
        let bundle = ExportBundle {
            layout: layout.clone(),
            settings: Settings::default(),
        };
        let (imported, _) = import_bundle(bundle, &[], &mut IdGenerator::with_seed(5));
        assert_eq!(imported.schema_version, LATEST_SCHEMA_VERSION);
        assert_eq!(
            imported
                .tabs
                .iter()
                .map(|t| &t.id)
                .collect::<HashSet<_>>()
                .len(),
            imported.tabs.len()
        );
        let mut imp_refs = Vec::new();
        for tab in &imported.tabs {
            assert_eq!(
                tab.entries.iter().collect::<HashSet<_>>().len(),
                tab.entries.len()
            );
            imp_refs.extend(tab.entries.iter());
        }
        assert_eq!(imp_refs.len(), imported.entries.len(), "导入后无孤儿 entry");
        assert!(
            imp_refs.iter().all(|e| imported.entries.contains_key(*e)),
            "导入后 tab 引用不得悬空"
        );
        assert_eq!(
            imported.hidden_targets.iter().collect::<HashSet<_>>().len(),
            imported.hidden_targets.len()
        );
        assert_eq!(
            imported
                .targets
                .values()
                .map(Target::identity_key)
                .collect::<HashSet<_>>()
                .len(),
            imported.targets.len()
        );
        let json = export_json(&imported, &Settings::default()).unwrap();
        assert_eq!(import_json(&json).unwrap().layout, imported);

        // prune_orphans：只删孤儿 entry 与无引用目标、不动 tab.entries 序列、二次幂等
        let before = layout.clone();
        let ref_e = before.referenced_entry_ids();
        let ref_t = before.referenced_target_ids();
        let report = prune_orphans(&mut layout);
        assert_eq!(report.entries, before.entries.len() - layout.entries.len());
        assert_eq!(report.targets, before.targets.len() - layout.targets.len());
        for id in before.entries.keys() {
            assert_eq!(
                layout.entries.contains_key(id),
                ref_e.contains(id.as_str()),
                "entry 保留 ⟺ 被分页引用"
            );
        }
        for (i, tab) in layout.tabs.iter().enumerate() {
            assert_eq!(
                tab.entries, before.tabs[i].entries,
                "prune 不改写分页 entries 列表"
            );
        }
        assert!(
            ref_t.iter().all(|t| layout.targets.contains_key(*t)),
            "被引用目标须保留"
        );
        assert!(before
            .hidden_targets
            .iter()
            .filter(|h| before.targets.contains_key(*h))
            .all(|h| layout.targets.contains_key(h)));
        assert!(layout
            .hidden_targets
            .iter()
            .all(|id| layout.targets.contains_key(id)));
        let snapshot = layout.clone();
        assert_eq!(prune_orphans(&mut layout), PruneReport::default());
        assert_eq!(layout, snapshot, "第二次 prune 幂等");
    }
}

/// 属性 4（I14）：normalize 幂等、空规范化不命中、matches(q)==matches(normalize(q))、子串单调。
#[test]
fn search_normalize_and_match_properties() {
    const CHARS: &[char] = &[
        'a', 'b', 'A', 'Z', '0', '9', ' ', '　', '-', '.', '（', '）', 'ü', 'Ü', '重', '庆', '行',
        '乐', '藏', '传', '调', '率', '微', '信', '银', '锁', '定', '☃',
    ];
    let mut rng = Rng::new(0x5EA2C4);
    for _ in 0..2000 {
        let gen = |rng: &mut Rng, max: usize| -> String {
            (0..rng.below(max))
                .map(|_| CHARS[rng.below(CHARS.len())])
                .collect()
        };
        let name = gen(&mut rng, 13);
        let query = gen(&mut rng, 7);
        let (norm_name, norm_q) = (normalize(&name), normalize(&query));
        assert_eq!(normalize(&norm_name), norm_name, "normalize 幂等");
        let idx = NameIndex::new(&name);
        if norm_q.is_empty() {
            assert!(!idx.matches(&query), "纯标点/空格查询不命中");
        }
        assert_eq!(
            idx.matches(&query),
            idx.matches(&norm_q),
            "查询规范化前后等价"
        );
        if !norm_name.is_empty() {
            assert!(
                idx.matches(&name) && idx.matches(&norm_name),
                "非空名称必被自身命中"
            );
        }
        if idx.matches(&query) {
            let chars: Vec<char> = norm_q.chars().collect();
            let start = rng.below(chars.len());
            let end = start + 1 + rng.below(chars.len() - start);
            let sub: String = chars[start..end].iter().collect();
            assert!(idx.matches(&sub), "命中查询的非空子串须继续命中");
        }
    }
}
