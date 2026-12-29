//! `*_tests.rs` 共用的最小夹具。看截断/对齐的快照样例在 `snapshots.rs`，两边不混用。

use super::snapshots::SYSTEM_FILES;
use icondock_core::fake::FakePlatform;
use icondock_core::layout_ops;
use icondock_core::model::{Display, IdGenerator, Layout, Panel, TabBarPos, Target};
use icondock_core::platform::{Monitor, Point, Rect};

/// 12 个路径各不相同的系统程序，路径不同图标键才不会撞车
const REAL_FILES: [&str; 12] = [
    SYSTEM_FILES[0],
    SYSTEM_FILES[1],
    SYSTEM_FILES[2],
    SYSTEM_FILES[3],
    SYSTEM_FILES[4],
    SYSTEM_FILES[5],
    SYSTEM_FILES[6],
    SYSTEM_FILES[7],
    SYSTEM_FILES[8],
    r"C:\Windows\System32\notepad.exe",
    r"C:\Windows\System32\calc.exe",
    r"C:\Windows\System32\mspaint.exe",
];

pub(super) fn layout_with(n: usize) -> Layout {
    let mut layout = Layout::default();
    let mut ids = IdGenerator::new();
    layout.panel = Panel {
        tab_bar: TabBarPos::Top,
        icon_size: 64,
    };
    let tab = layout_ops::create_tab(&mut layout, &mut ids);
    for (i, path) in REAL_FILES.iter().take(n).enumerate() {
        let target = Target::File {
            path: (*path).to_owned(),
            display: Display {
                name: Some(format!("程序 {i}")),
                ..Display::default()
            },
        };
        layout_ops::add_target_to_tab(&mut layout, &tab, &target, &mut ids)
            .expect("加入分页不应失败");
    }
    layout
}

/// `panel::show` 必须读到显示器与屏内光标才会落位，这里给假平台补一块主屏
pub(super) fn give_monitor_and_cursor(platform: &FakePlatform) {
    platform.with_state(|st| {
        st.monitors = vec![Monitor {
            bounds: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            scale_factor: 1.0,
            is_primary: true,
        }];
        st.cursor = Some(Point { x: 100, y: 100 });
    });
}
