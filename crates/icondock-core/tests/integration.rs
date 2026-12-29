//! 把存储、布局操作、应用库和搜索串起来的端到端测试；用 [`FakePlatform`] 和临时目录，不碰真实系统。

use std::collections::HashMap;
use std::path::PathBuf;

use icondock_core::fake::{FakePlatform, FakeState};
use icondock_core::layout_ops::{self, LayoutError, PruneReport};
use icondock_core::library::{self, LibraryInput, LibraryQuery, TypeFilter};
use icondock_core::model::{Display, IdGenerator, Layout, Settings, SystemTool, Tab, Target};
use icondock_core::ordering;
use icondock_core::platform::{LibrarySource, ScannedTarget};
use icondock_core::search::NameIndex;
use icondock_core::storage;

fn lnk(path: &str) -> Target {
    Target::Lnk {
        path: path.to_owned(),
        display: Display::default(),
        resolved: None,
    }
}

fn appx(aumid: &str) -> Target {
    Target::Appx {
        aumid: aumid.to_owned(),
        display: Display::default(),
    }
}

fn scanned(target: Target, name: &str) -> ScannedTarget {
    ScannedTarget {
        target,
        name: name.to_owned(),
        source: LibrarySource::UserStartMenu,
    }
}

fn library_platform(dir: &std::path::Path) -> FakePlatform {
    let shortcut_targets: HashMap<PathBuf, Option<PathBuf>> =
        [("记事本.lnk", "notepad.exe"), ("画图.lnk", "mspaint.exe")]
            .into_iter()
            .map(|(lnk_name, exe_name)| {
                let lnk_path = dir.join(lnk_name);
                let exe_path = dir.join(exe_name);
                std::fs::write(&lnk_path, b"").expect("创建文件不应失败");
                std::fs::write(&exe_path, b"").expect("创建文件不应失败");
                (lnk_path, Some(exe_path))
            })
            .collect();

    FakePlatform::new(FakeState {
        shortcut_targets,
        ..Default::default()
    })
}

fn scan_for(dir: &std::path::Path) -> Vec<ScannedTarget> {
    vec![
        scanned(
            lnk(dir.join("记事本.lnk").to_str().expect("路径可显示")),
            "记事本",
        ),
        scanned(
            lnk(dir.join("画图.lnk").to_str().expect("路径可显示")),
            "画图",
        ),
        scanned(
            appx("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            "计算器",
        ),
    ]
}

#[test]
fn full_flow_store_view_search_and_persist() {
    let dir = tempfile::tempdir().expect("临时目录不应失败");
    let data_dir = dir.path().join("config");
    std::fs::create_dir(&data_dir).expect("建目录不应失败");
    let platform = library_platform(dir.path());
    let scan = scan_for(dir.path());

    let settings = storage::load_settings(&data_dir)
        .expect("读取不应失败")
        .into_value();
    let mut layout = storage::load_layout(&data_dir)
        .expect("读取不应失败")
        .into_value();
    assert_eq!(settings, Settings::default());
    assert!(layout.tabs.is_empty());

    let mut ids = IdGenerator::with_seed(0x7f3a);
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let notepad = lnk(dir.path().join("记事本.lnk").to_str().expect("路径可显示"));
    let entry =
        layout_ops::add_target_to_tab(&mut layout, &tab, &notepad, &mut ids).expect("加入不应失败");

    let mut view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: settings.library_filter_enabled,
    });
    view.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(view.len(), 3);
    let pinned: Vec<bool> = view.iter().map(|item| item.in_tabs).collect();
    assert_eq!(pinned, vec![false, false, true], "只有记事本已加入");
    assert!(
        view.iter().all(|item| !item.invalid),
        "测试库里的目标都有效"
    );

    let mut hits: Vec<_> = view
        .iter()
        .filter(|item| NameIndex::new(&item.name).matches("ht"))
        .collect();
    ordering::sort_pinned_first(&mut hits, |item| item.in_tabs, |item| &item.name, &platform);
    assert_eq!(
        hits.len(),
        1,
        "ht 应只命中画图：{:?}",
        hits.iter().map(|i| &i.name).collect::<Vec<_>>()
    );
    assert_eq!(hits[0].name, "画图");
    let mut hits: Vec<_> = view
        .iter()
        .filter(|item| NameIndex::new(&item.name).matches("jsq"))
        .collect();
    ordering::sort_pinned_first(&mut hits, |item| item.in_tabs, |item| &item.name, &platform);
    assert_eq!(hits.len(), 1, "jsq 应只命中计算器");
    assert_eq!(hits[0].name, "计算器");

    // 「ji」同时命中记事本和计算器，纯按名称计算器在前，但已加入分页的记事本要排到前面
    let mut hits: Vec<_> = view
        .iter()
        .filter(|item| NameIndex::new(&item.name).matches("ji"))
        .collect();
    ordering::sort_pinned_first(&mut hits, |item| item.in_tabs, |item| &item.name, &platform);
    let names: Vec<&str> = hits.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["记事本", "计算器"],
        "已加入分页的记事本应排前面：{names:?}"
    );

    let painting = lnk(dir.path().join("画图.lnk").to_str().expect("路径可显示"));
    let painting_entry = layout_ops::add_target_to_tab(&mut layout, &tab, &painting, &mut ids)
        .expect("加入不应失败");
    let painting_id = layout.entries[&painting_entry].target.clone();
    layout_ops::hide_target(&mut layout, &painting_id);
    assert!(layout.is_target_hidden(&painting_id));
    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: settings.library_filter_enabled,
    });
    let painting_item = view
        .iter()
        .find(|item| item.name == "画图")
        .expect("画图仍在视图里");
    assert!(painting_item.hidden);
    let query = LibraryQuery::default();
    let visible = library::filter_items(&view, &query);
    assert!(
        !visible.iter().any(|item| item.name == "画图"),
        "默认筛选不显示隐藏项"
    );

    std::fs::remove_file(dir.path().join("notepad.exe")).expect("删除不应失败");
    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: settings.library_filter_enabled,
    });
    let notepad_item = view
        .iter()
        .find(|item| item.name == "记事本")
        .expect("记事本在视图里");
    assert!(notepad_item.invalid, "解析出的目标文件不存在应判失效");

    let painting2 = lnk(dir.path().join("画图.lnk").to_str().expect("路径可显示"));
    layout_ops::relocate_entry(&mut layout, &entry, &painting2, &mut ids)
        .expect("重新定位不应失败");
    let report: PruneReport = layout_ops::prune_orphans(&mut layout);
    assert_eq!(report.entries, 0);
    assert_eq!(report.targets, 1, "记事本旧目标被清理");
    assert_eq!(layout.targets.len(), 1, "只剩被引用的画图目标");

    settings.sync_panel(&mut layout.panel);
    storage::save_layout(&data_dir, &layout).expect("保存不应失败");
    let reloaded = storage::load_layout(&data_dir).expect("读取不应失败");
    assert_eq!(reloaded, storage::LoadOutcome::Loaded(layout.clone()));
    let (loaded, _) = reloaded.as_parts();
    assert_eq!(loaded.panel.icon_size, settings.icon_size);
    assert_eq!(
        loaded.entries[&entry].target, loaded.entries[&painting_entry].target,
        "重新定位与复用后两个条目指向同一目标"
    );
}

#[test]
fn corrupted_config_recovery_end_to_end() {
    let dir = tempfile::tempdir().expect("临时目录不应失败");
    let data_dir = dir.path().join("config");
    std::fs::create_dir(&data_dir).expect("建目录不应失败");

    let mut layout = Layout::default();
    layout.tabs.push(Tab {
        id: "tab-1".to_owned(),
        name: "常用".to_owned(),
        entries: Vec::new(),
    });
    storage::save_layout(&data_dir, &layout).expect("保存不应失败");

    std::fs::write(data_dir.join(storage::LAYOUT_FILE), "broken").expect("写入不应失败");
    let outcome = storage::load_layout(&data_dir).expect("读取不应失败");
    let (value, backup) = outcome.as_parts();
    assert_eq!(*value, Layout::default(), "损坏后恢复默认");
    assert_eq!(
        backup
            .expect("应有备份")
            .file_name()
            .expect("有文件名")
            .to_str(),
        Some("layout.json.bak")
    );

    std::fs::write(
        data_dir.join(storage::SETTINGS_FILE),
        r#"{ "schema_version": 999 }"#,
    )
    .expect("写入不应失败");
    let outcome = storage::load_settings(&data_dir).expect("读取不应失败");
    let (value, backup) = outcome.as_parts();
    assert_eq!(*value, Settings::default());
    assert!(backup.is_some());
}

#[test]
fn export_import_round_trip_matches_current_machine() {
    let dir = tempfile::tempdir().expect("临时目录不应失败");
    let platform = library_platform(dir.path());
    let scan = scan_for(dir.path());

    let mut exported_layout = Layout::default();
    let mut ids = IdGenerator::with_seed(0xabcd);
    let tab = layout_ops::create_tab(&mut exported_layout, &mut ids);
    layout_ops::add_target_to_tab(
        &mut exported_layout,
        &tab,
        &lnk(dir.path().join("记事本.lnk").to_str().expect("路径可显示")),
        &mut ids,
    )
    .expect("加入不应失败");
    layout_ops::add_target_to_tab(
        &mut exported_layout,
        &tab,
        &appx("Gone.App_8wekyb3d8bbwe!App"),
        &mut ids,
    )
    .expect("加入不应失败");
    let mut exported_settings = Settings::default();
    exported_settings.set_tool_enabled(SystemTool::Logoff, true);

    let json = layout_ops::export_json(&exported_layout, &exported_settings).expect("导出不应失败");
    let bundle = layout_ops::import_json(&json).expect("导入不应失败");
    let (imported_layout, imported_settings) = layout_ops::import_bundle(bundle, &scan, &mut ids);

    let notepad_targets: Vec<&Target> = imported_layout
        .targets
        .values()
        .filter(|t| matches!(t, Target::Lnk { .. }))
        .collect();
    assert_eq!(notepad_targets.len(), 1);
    assert_eq!(
        notepad_targets[0],
        &lnk(dir.path().join("记事本.lnk").to_str().expect("路径可显示")),
        "导入的目标换成当前机器的对象"
    );
    assert!(imported_layout
        .targets
        .values()
        .any(|t| matches!(t, Target::Appx { aumid, .. } if aumid == "Gone.App_8wekyb3d8bbwe!App")));

    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &imported_layout,
        scan: &scan,
        filter_enabled: true,
    });
    let notepad = view
        .iter()
        .find(|item| item.name == "记事本")
        .expect("记事本在");
    assert!(!notepad.invalid);
    assert!(notepad.in_tabs);
    let gone = view
        .iter()
        .find(|item| matches!(&item.target, Target::Appx { aumid, .. } if aumid == "Gone.App_8wekyb3d8bbwe!App"))
        .expect("消失的应用在");
    assert!(gone.invalid, "不在本机扫描里的商店应用判失效");

    assert_eq!(imported_settings, exported_settings);
    assert!(imported_settings.is_tool_enabled(SystemTool::Logoff));

    let data_dir = dir.path().join("config");
    std::fs::create_dir(&data_dir).expect("建目录不应失败");
    storage::save_layout(&data_dir, &imported_layout).expect("保存不应失败");
    assert_eq!(
        storage::load_layout(&data_dir).expect("读取不应失败"),
        storage::LoadOutcome::Loaded(imported_layout)
    );
}

#[test]
fn system_tools_page_is_generated_from_settings_not_layout() {
    // 系统工具分页由设置勾选生成，不进 tabs；关机这类危险工具需要确认
    let settings = Settings::default();
    assert!(settings.is_tool_enabled(SystemTool::ThisPc));
    assert!(!settings.is_tool_enabled(SystemTool::Logoff));
    assert!(SystemTool::Shutdown.needs_confirmation());
    assert_eq!(SystemTool::RecycleBin.display_name(), "回收站");

    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(9);
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    layout_ops::add_target_to_tab(
        &mut layout,
        &tab,
        &Target::System {
            tool: SystemTool::Shutdown,
        },
        &mut ids,
    )
    .expect("加入不应失败");
    let report = layout_ops::prune_orphans(&mut layout);
    assert_eq!(report, PruneReport::default());

    let mut layout = Layout::default();
    layout.targets.insert(
        "t-sys".to_owned(),
        Target::System {
            tool: SystemTool::Shutdown,
        },
    );
    let report = layout_ops::prune_orphans(&mut layout);
    assert_eq!(report.targets, 1);
    assert!(!layout.targets.contains_key("t-sys"));
}

#[test]
fn filter_and_type_query_together_shape_the_add_window() {
    let dir = tempfile::tempdir().expect("临时目录不应失败");
    let platform = library_platform(dir.path());
    let mut scan = scan_for(dir.path());
    scan.push(scanned(lnk("C:\\nowhere\\某软件 卸载.lnk"), "某软件 卸载"));
    scan.push(scanned(lnk("C:\\nowhere\\Setup Guide.lnk"), "Setup Guide"));

    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(1);
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    layout_ops::add_target_to_tab(
        &mut layout,
        &tab,
        &lnk(dir.path().join("记事本.lnk").to_str().expect("路径可显示")),
        &mut ids,
    )
    .expect("加入不应失败");

    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: true,
    });
    assert_eq!(
        view.iter().filter(|item| item.filtered).count(),
        2,
        "卸载与 Setup 被过滤"
    );

    let query = LibraryQuery {
        only_not_in_tabs: true,
        ..LibraryQuery::default()
    };
    let visible = library::filter_items(&view, &query);
    let names: Vec<&str> = visible.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["画图", "计算器"],
        "卸载/Setup 被滤掉，记事本已加入：{names:?}"
    );

    let query = LibraryQuery {
        only_not_in_tabs: true,
        type_filter: TypeFilter::App,
        ..LibraryQuery::default()
    };
    let apps = library::filter_items(&view, &query);
    assert_eq!(apps.len(), 2);
    assert_eq!(
        apps.iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        vec!["画图", "计算器"]
    );

    // 关键词过滤和失效隐藏是两个独立开关
    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &scan,
        filter_enabled: false,
    });
    let query = LibraryQuery {
        include_invalid: true,
        ..LibraryQuery::default()
    };
    let visible = library::filter_items(&view, &query);
    assert_eq!(visible.len(), view.len(), "规则关闭时没有 filtered 项");
}

#[test]
fn unknown_target_entries_become_invalid_and_can_be_relocated() {
    let dir = tempfile::tempdir().expect("临时目录不应失败");
    let sub_dir = dir.path().join("工作目录");
    std::fs::create_dir(&sub_dir).expect("建子目录不应失败");
    let platform = FakePlatform::new(FakeState::default());
    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(2);
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let folder = Target::Folder {
        path: sub_dir.to_str().expect("路径可显示").to_owned(),
        display: Display::default(),
    };
    let entry = layout_ops::add_target_to_tab(&mut layout, &tab, &folder, &mut ids).expect("");
    let target_id = layout.entries[&entry].target.clone();

    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &[],
        filter_enabled: true,
    });
    let item = view
        .iter()
        .find(|i| i.id.as_deref() == Some(target_id.as_str()))
        .expect("视图里应有该目标");
    assert!(!item.invalid, "存在的文件夹不失效");
    assert_eq!(item.name, "工作目录", "默认名取路径末段");

    std::fs::remove_dir(&sub_dir).expect("删除目录不应失败");
    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &[],
        filter_enabled: true,
    });
    let item = view
        .iter()
        .find(|i| i.id.as_deref() == Some(target_id.as_str()))
        .expect("视图里应有该目标");
    assert!(item.invalid, "目录不存在应判失效");

    let file_path = dir.path().join("替代文件.txt");
    std::fs::write(&file_path, b"x").expect("创建文件不应失败");
    let new_target = Target::File {
        path: file_path.to_str().expect("路径可显示").to_owned(),
        display: Display::default(),
    };
    layout_ops::relocate_entry(&mut layout, &entry, &new_target, &mut ids)
        .expect("重新定位不应失败");
    let view = library::build_library_view(&LibraryInput {
        platform: &platform,
        layout: &layout,
        scan: &[],
        filter_enabled: true,
    });
    let new_id = &layout.entries[&entry].target;
    let item = view
        .iter()
        .find(|i| i.id.as_deref() == Some(new_id.as_str()))
        .expect("新目标在视图里");
    assert!(!item.invalid, "重新定位后指向存在的文件");
}

#[test]
fn dangling_references_survive_prune_until_tabs_are_edited() {
    // 分页里引用了不存在的条目 ID 时，数据层不擅自改写分页列表，留着由界面编辑时清掉
    let mut layout = Layout::default();
    let mut ids = IdGenerator::with_seed(3);
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let entry =
        layout_ops::add_target_to_tab(&mut layout, &tab, &lnk("C:\\a.lnk"), &mut ids).expect("");
    layout
        .find_tab_mut(&tab)
        .expect("分页应在")
        .entries
        .push("e-ghost".to_owned());

    let report = layout_ops::prune_orphans(&mut layout);
    assert_eq!(report, PruneReport::default(), "分页里的引用都算被引用");
    assert_eq!(
        layout_ops::remove_entry(&mut layout, "e-ghost"),
        Err(LayoutError::EntryNotFound("e-ghost".to_owned()))
    );
    layout_ops::move_entry(&mut layout, &entry, &tab, 0).expect("移动不应失败");
    layout_ops::delete_tab(&mut layout, &tab).expect("删除不应失败");
    assert!(layout.entries.is_empty());
}
