//! 扫描线程带回的失效判定表的三个行为：
//! 1. 表里有的条目，重建视图时直接采信表，不在主线程现算；
//! 2. 表里没有的条目，回退主线程现算；
//! 3. `scan_with_invalid` 返回的表覆盖全部扫描条目（与现算结果一致）。
//!
//! 全部走真实的 `attach` 与假平台，`apply_scan` 模拟扫描完成回调。

use icondock_core::model::{Display, Settings, Target};
use icondock_core::platform::{LibrarySource, ScannedTarget};

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

/// 一个指向不存在路径的快捷方式：文件不存在，现算必定判失效。
fn dead_lnk() -> Target {
    Target::Lnk {
        path: r"C:\nowhere\不存在.lnk".to_owned(),
        display: Display::default(),
        resolved: None,
    }
}

/// 只含 `dead_lnk` 一条的扫描结果。
fn scan_of(target: &Target) -> Vec<ScannedTarget> {
    vec![ScannedTarget {
        target: target.clone(),
        name: "坏掉的程序".to_owned(),
        source: LibrarySource::UserStartMenu,
    }]
}

#[test]
fn 表里标有效的条目重建时不再现算() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let dead = dead_lnk();
    let scan = scan_of(&dead);
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(1), &Settings::default(), &scan);
    // 把这条在表里标成"有效"（尽管它指向不存在的路径）：
    // 重建视图必须信表，不能现算——现算会把它判成失效
    let invalid = super::dispatch(|st| {
        st.scan_invalid.insert(dead.clone(), false);
        st.apply_scan(scan.clone());
        st.library
            .iter()
            .find(|item| item.target == dead)
            .map(|item| item.invalid)
    })
    .expect("状态应当已初始化");
    assert_eq!(
        invalid,
        Some(false),
        "表里标成有效的条目，重建后必须还是有效"
    );
}

#[test]
fn 表里没有的条目回退主线程现算() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let dead = dead_lnk();
    let scan = scan_of(&dead);
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(1), &Settings::default(), &scan);
    // 表保持为空：这条不在表里，按现算规则（路径不存在）判失效
    let invalid = super::dispatch(|st| {
        st.scan_invalid.clear();
        st.apply_scan(scan.clone());
        st.library
            .iter()
            .find(|item| item.target == dead)
            .map(|item| item.invalid)
    })
    .expect("状态应当已初始化");
    assert_eq!(invalid, Some(true), "表里没有的条目按现算规则判失效");
}

#[test]
fn 扫描线程带回的表覆盖全部扫描条目且与现算一致() {
    use std::path::PathBuf;

    use icondock_core::fake::{FakePlatform, FakeState};
    use icondock_core::library;
    use std::collections::HashMap;

    let ok = Target::File {
        path: r"C:\Windows\explorer.exe".to_owned(),
        display: Display::default(),
    };
    let dead = dead_lnk();
    let appx = Target::Appx {
        aumid: "Vendor.Gone_8wekyb3d8bbwe!App".to_owned(),
        display: Display::default(),
    };
    let platform = FakePlatform::new(FakeState {
        library: vec![
            ScannedTarget {
                target: ok.clone(),
                name: "资源管理器".to_owned(),
                source: LibrarySource::UserStartMenu,
            },
            ScannedTarget {
                target: dead.clone(),
                name: "坏掉的程序".to_owned(),
                source: LibrarySource::UserStartMenu,
            },
            ScannedTarget {
                target: appx.clone(),
                name: "商店应用".to_owned(),
                source: LibrarySource::AppsFolder,
            },
        ],
        shortcut_targets: HashMap::from([(
            PathBuf::from(r"C:\Windows\explorer.exe"),
            Some(PathBuf::from(r"C:\Windows\explorer.exe")),
        )]),
        ..Default::default()
    });

    let (scan, table) = super::scan_with_invalid(&platform).expect("假平台扫描不应失败");
    assert_eq!(scan.len(), 3, "扫描结果应当原样带回");
    // 每个扫描条目都在表里，且没有多余的键
    assert_eq!(table.len(), scan.len(), "表应当恰好覆盖全部扫描条目");
    for scanned in &scan {
        assert!(
            table.contains_key(&scanned.target),
            "表里缺 {}",
            scanned.target.identity_key()
        );
    }
    // 判定值与主线程现算一致：文件存在判有效、快捷方式目标不存在判失效、
    // 商店应用在扫描里判有效
    let known = library::known_aumids(&scan);
    for scanned in &scan {
        let expected = library::is_target_invalid(&scanned.target, &known, &platform);
        assert_eq!(
            table[&scanned.target],
            expected,
            "{} 的判定应与现算一致",
            scanned.target.identity_key()
        );
    }
    assert!(!table[&ok], "存在的文件应判有效");
    assert!(table[&dead], "指向不存在路径的快捷方式应判失效");
    assert!(!table[&appx], "扫描里有的商店应用应判有效");
}

/// 扫描日志里的来源分布：两级开始菜单合并计数，商店应用与桌面各算各的，顺序固定。
#[test]
fn 扫描日志按来源计数() {
    let entry = |name: &str, source| ScannedTarget {
        target: Target::Url {
            url: format!("https://example.com/{name}"),
            display: Display::default(),
        },
        name: name.to_owned(),
        source,
    };
    assert_eq!(
        super::summarize_sources(&[]),
        "开始菜单 0、商店应用 0、桌面 0"
    );
    let scan = vec![
        entry("a", LibrarySource::UserStartMenu),
        entry("b", LibrarySource::CommonStartMenu),
        entry("c", LibrarySource::CommonStartMenu),
        entry("d", LibrarySource::AppsFolder),
        entry("e", LibrarySource::Desktop),
    ];
    assert_eq!(
        super::summarize_sources(&scan),
        "开始菜单 3、商店应用 1、桌面 1"
    );
}

#[test]
fn 删除桌面快捷方式后布局条目仍有效并保留解析快照() {
    use super::snapshots::wait_for_launch;
    use icondock_core::layout_ops;
    use icondock_core::model::{IdGenerator, Layout, ResolvedShortcut};

    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let app_file = dir.path().join("Demo.exe");
    std::fs::write(&app_file, b"").unwrap();
    let dead_lnk = dir.path().join("Demo.lnk");
    let target = Target::Lnk {
        path: dead_lnk.to_string_lossy().into_owned(),
        display: Display {
            name: Some("演示程序".to_owned()),
            ..Display::default()
        },
        resolved: Some(ResolvedShortcut {
            path: app_file.to_string_lossy().into_owned(),
            args: Some("--profile demo".to_owned()),
            working_dir: Some(dir.path().to_string_lossy().into_owned()),
        }),
    };
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let entry_id = layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids).unwrap();
    let target_id = layout.entries.get(&entry_id).unwrap().target.clone();
    let (_app, _windows, platform) = build_panel(dir.path(), &layout, &Settings::default(), &[]);
    let invalid = super::dispatch(|st| {
        st.library
            .iter()
            .find(|item| item.id.as_deref() == Some(target_id.as_str()))
            .map(|item| item.invalid)
    })
    .expect("状态应当已初始化");
    assert_eq!(
        invalid,
        Some(false),
        "桌面快捷方式删了但保存的目标还在，不应判失效"
    );

    super::dispatch(|st| st.run_entry(&entry_id, None)).expect("状态应当已初始化");
    let request = wait_for_launch(&platform);
    match request.target {
        Target::Lnk {
            resolved: Some(saved),
            ..
        } => {
            assert_eq!(saved.path, app_file.to_string_lossy());
            assert_eq!(saved.args.as_deref(), Some("--profile demo"));
        }
        other => panic!("启动请求应当保留快捷方式与其解析快照：{other:?}"),
    }
}

#[test]
fn 扫描结果补全旧布局快捷方式的解析快照() {
    use icondock_core::layout_ops;
    use icondock_core::model::{IdGenerator, Layout, ResolvedShortcut};

    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let lnk = dir.path().join("旧.lnk");
    std::fs::write(&lnk, b"").unwrap();
    let old = Target::Lnk {
        path: lnk.to_string_lossy().into_owned(),
        display: Display::default(),
        resolved: None,
    };
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let entry_id = layout_ops::add_target_to_tab(&mut layout, &tab, &old, &mut ids).unwrap();
    let target_id = layout.entries.get(&entry_id).unwrap().target.clone();
    let scanned = Target::Lnk {
        path: lnk.to_string_lossy().into_owned(),
        display: Display::default(),
        resolved: Some(ResolvedShortcut {
            path: r"C:\Apps\Old.exe".to_owned(),
            args: None,
            working_dir: None,
        }),
    };
    let scan = vec![ScannedTarget {
        target: scanned,
        name: "旧".to_owned(),
        source: LibrarySource::Desktop,
    }];
    let (_app, _windows, _platform) = build_panel(dir.path(), &layout, &Settings::default(), &scan);
    let resolved = super::dispatch(|st| match st.layout.targets.get(&target_id) {
        Some(Target::Lnk { resolved, .. }) => resolved.clone(),
        _ => None,
    })
    .expect("状态应当已初始化");
    assert_eq!(
        resolved.map(|saved| saved.path),
        Some(r"C:\Apps\Old.exe".to_owned()),
        "旧布局条目应被扫描结果补全"
    );
}
