//! 双击防抖回归测试，防抖窗口为 400 毫秒，全部走真实的 `attach` 与假平台。

use std::time::{Duration, Instant};

use icondock_core::fake::FakePlatform;
use icondock_core::model::{Display, Settings, Target};
use icondock_core::platform::{LibrarySource, ScannedTarget};

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;

fn file_target(path: &str) -> Target {
    Target::File {
        path: path.to_owned(),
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

/// 等假平台记录到至少 `n` 条启动请求，最多等 5 秒。
fn wait_for_launches(platform: &FakePlatform, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.with_state(|st| st.launches.len()) < n {
        assert!(Instant::now() < deadline, "没有等到第 {n} 条启动请求");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 启动在后台线程执行，先等 `ms` 毫秒再读数，确保异步请求有时间到达。
fn launches_after(platform: &FakePlatform, ms: u64) -> usize {
    std::thread::sleep(Duration::from_millis(ms));
    platform.with_state(|st| st.launches.len())
}

#[test]
fn 连续两次启动同一条目只记一次() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, _windows, platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    let entry_id =
        super::dispatch(|st| st.layout.tabs[0].entries[0].clone()).expect("状态应当已初始化");

    super::dispatch(|st| st.run_entry(&entry_id, None)).expect("状态应当已初始化");
    wait_for_launches(&platform, 1);

    super::dispatch(|st| st.run_entry(&entry_id, None)).expect("状态应当已初始化");
    assert_eq!(
        launches_after(&platform, 300),
        1,
        "双击的第二次不得再启动一次"
    );
    let _ = app;
}

#[test]
fn 添加窗口连续两次点同一条只加一个() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let scan = vec![scanned(
        file_target(r"C:\Windows\explorer.exe"),
        "资源管理器",
    )];
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(1), &Settings::default(), &scan);

    super::dispatch(|st| {
        st.open_add_window();
        st.add_item_clicked(0, false, false);
        st.add_item_clicked(0, false, false);
        let entries = st.layout.tabs[0].entries.len();
        st.close_add_window();
        entries
    })
    .expect("状态应当已初始化");
    let entries = super::dispatch(|st| st.layout.tabs[0].entries.len()).expect("状态应当已初始化");
    assert_eq!(entries, 2, "初始 1 条 + 双击只加 1 条，不得加进两条");
}

#[test]
fn 连续点两个不同条目各自生效() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let scan = vec![
        scanned(file_target(r"C:\Windows\explorer.exe"), "资源管理器"),
        scanned(file_target(r"C:\Windows\regedit.exe"), "注册表"),
    ];
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(1), &Settings::default(), &scan);

    super::dispatch(|st| {
        st.open_add_window();
        st.add_item_clicked(0, false, false);
        st.add_item_clicked(1, false, false);
        st.close_add_window();
    })
    .expect("状态应当已初始化");
    let entries = super::dispatch(|st| st.layout.tabs[0].entries.len()).expect("状态应当已初始化");
    assert_eq!(
        entries, 3,
        "初始 1 条 + 两个不同条目各加 1 条，防抖不得误伤"
    );
}

#[test]
fn 过了防抖窗口再点同一条目生效() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let scan = vec![scanned(
        file_target(r"C:\Windows\explorer.exe"),
        "资源管理器",
    )];
    let (_app, _windows, _platform) =
        build_panel(dir.path(), &layout_with(1), &Settings::default(), &scan);

    super::dispatch(|st| {
        st.open_add_window();
        st.add_item_clicked(0, false, false);
        st.close_add_window();
    })
    .expect("状态应当已初始化");
    std::thread::sleep(Duration::from_millis(450));
    super::dispatch(|st| {
        st.open_add_window();
        st.add_item_clicked(0, false, false);
        st.close_add_window();
    })
    .expect("状态应当已初始化");
    let entries = super::dispatch(|st| st.layout.tabs[0].entries.len()).expect("状态应当已初始化");
    assert_eq!(entries, 3, "防抖窗口外的重复点击应正常生效");
}
