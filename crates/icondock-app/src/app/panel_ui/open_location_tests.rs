//! 「打开所在位置」（动作 [`super::menus::action::OPEN_LOCATION`]）对各类条目的行为：
//! 快捷方式穿透到目标本体；解析失败、目标为空、目标不存在时留在快捷方式自己；
//! 文件条目仍是自身路径（行为不变）。
//!
//! 启动线程是异步的：读 `launches` 前每 10 毫秒轮询一次，最多等 3 秒。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use icondock_core::fake::FakePlatform;
use icondock_core::layout_ops;
use icondock_core::model::{
    Display, IdGenerator, Layout, Panel, Settings, SystemTool, TabBarPos, Target,
};
use icondock_core::platform::LaunchRequest;

use super::snapshots::{build_panel, install_platform};

/// 造一个只含 `target` 一个条目的布局，返回（布局，条目 ID）。
fn layout_of(target: &Target) -> (Layout, String) {
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    layout.panel = Panel {
        tab_bar: TabBarPos::Top,
        icon_size: 64,
    };
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    let entry_id = layout_ops::add_target_to_tab(&mut layout, &tab, target, &mut ids)
        .expect("加入分页不应失败");
    (layout, entry_id)
}

/// 搭一个只含 `target` 一个条目的面板，登记快捷方式解析表，返回（条目 ID，假平台）。
fn panel_with(
    dir: &Path,
    target: &Target,
    shortcut_targets: HashMap<PathBuf, Option<PathBuf>>,
) -> (String, std::sync::Arc<FakePlatform>) {
    let (layout, entry_id) = layout_of(target);
    let (_app, _windows, platform) = build_panel(dir, &layout, &Settings::default(), &[]);
    platform.with_state(|st| st.shortcut_targets.extend(shortcut_targets));
    (entry_id, platform)
}

/// 触发「打开所在位置」。
fn open_location(entry_id: &str) {
    super::dispatch(|st| st.entry_menu_action(entry_id, super::menus::action::OPEN_LOCATION))
        .expect("状态应当已初始化");
}

/// 等后台线程把启动请求记下来：每 10 毫秒查一次，最多等 3 秒。
/// 超时就断言失败，并把已拿到的请求打印出来。
fn wait_for_launches(platform: &FakePlatform, count: usize) -> Vec<LaunchRequest> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let launches = platform.with_state(|st| st.launches.clone());
        if launches.len() >= count {
            return launches;
        }
        assert!(
            Instant::now() < deadline,
            "等待启动请求超时，实际记录：{launches:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 断言恰好一条请求：目标是 explorer.exe，`args` 是对 `expected` 的 `/select,`。
fn assert_reveal(launches: &[LaunchRequest], expected: &Path) {
    assert_eq!(launches.len(), 1, "应恰好一条启动请求，实际：{launches:?}");
    let request = &launches[0];
    let Target::File { path, .. } = &request.target else {
        panic!(
            "启动目标应是文件（explorer.exe），实际：{:?}",
            request.target
        );
    };
    assert!(
        path.ends_with("explorer.exe"),
        "启动目标应是 explorer.exe，实际：{path}"
    );
    assert_eq!(
        request.args,
        Some(format!("/select,\"{}\"", expected.display())),
        "应为定位到 {} 的 /select 参数",
        expected.display()
    );
}

/// 一个指向 `target_path` 的快捷方式条目（解析表由调用方另行登记）。
fn lnk_target(lnk_path: &Path) -> Target {
    Target::Lnk {
        path: lnk_path.to_string_lossy().into_owned(),
        display: Display::default(),
        resolved: None,
    }
}

#[test]
fn lnk_with_existing_target_reveals_target() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    // 目标文件真实存在
    let target_path = dir.path().join("app_body.exe");
    std::fs::write(&target_path, b"stub").expect("写目标文件不应失败");
    let lnk_path = dir.path().join("shortcut.lnk");
    let (entry_id, platform) = panel_with(
        dir.path(),
        &lnk_target(&lnk_path),
        HashMap::from([(lnk_path.clone(), Some(target_path.clone()))]),
    );

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &target_path);
}

#[test]
fn lnk_with_missing_target_falls_back_to_lnk() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    // 临时目录里没有这个目标文件
    let missing_target = dir.path().join("gone").join("app_body.exe");
    let lnk_path = dir.path().join("shortcut.lnk");
    let (entry_id, platform) = panel_with(
        dir.path(),
        &lnk_target(&lnk_path),
        HashMap::from([(lnk_path.clone(), Some(missing_target))]),
    );

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &lnk_path);
}

#[test]
fn lnk_resolution_error_falls_back_to_lnk() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let lnk_path = dir.path().join("shortcut.lnk");
    // 解析表里没有这条 .lnk：shortcut_target 返回 NotFound
    let (entry_id, platform) = panel_with(dir.path(), &lnk_target(&lnk_path), HashMap::new());

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &lnk_path);
}

#[test]
fn file_entry_reveals_itself() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let file_path = dir.path().join("plain_app.exe");
    std::fs::write(&file_path, b"stub").expect("写目标文件不应失败");
    let (entry_id, platform) = panel_with(
        dir.path(),
        &Target::File {
            path: file_path.to_string_lossy().into_owned(),
            display: Display::default(),
        },
        HashMap::new(),
    );

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &file_path);
}

#[test]
fn lnk_with_empty_target_falls_back_to_lnk() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let lnk_path = dir.path().join("shortcut.lnk");
    // 解析表里值是 None：目标为空（MSI 广告快捷方式）
    let (entry_id, platform) = panel_with(
        dir.path(),
        &lnk_target(&lnk_path),
        HashMap::from([(lnk_path.clone(), None)]),
    );

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &lnk_path);
}

#[test]
fn folder_entry_reveals_itself() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let folder_path = dir.path().join("工具箱");
    std::fs::create_dir(&folder_path).expect("建文件夹不应失败");
    let (entry_id, platform) = panel_with(
        dir.path(),
        &Target::Folder {
            path: folder_path.to_string_lossy().into_owned(),
            display: Display::default(),
        },
        HashMap::new(),
    );

    open_location(&entry_id);
    let launches = wait_for_launches(&platform, 1);
    assert_reveal(&launches, &folder_path);
}

#[test]
fn targets_without_disk_path_launch_nothing() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let no_path = [
        Target::Appx {
            aumid: "IconDock.Test_0000000000000!App".to_owned(),
            display: Display::default(),
        },
        Target::Url {
            url: "https://example.com/".to_owned(),
            display: Display::default(),
        },
        Target::System {
            tool: SystemTool::TaskManager,
        },
    ];
    // 每个目标各搭一个面板（面板只含这一个条目），逐个触发后都不该有启动请求
    for target in &no_path {
        let (entry_id, platform) = panel_with(dir.path(), target, HashMap::new());
        open_location(&entry_id);
        // 反向断言只能等一小段：后台线程若要发请求，这段时间里早该记下了
        std::thread::sleep(Duration::from_millis(300));
        let launches = platform.with_state(|st| st.launches.clone());
        assert!(
            launches.is_empty(),
            "{target:?} 没有磁盘路径，不应产生启动请求，实际：{launches:?}"
        );
    }
}
