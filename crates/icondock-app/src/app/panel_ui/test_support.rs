//! 行为回归测试（`*_tests.rs`）共用的样板：最小样例布局、假平台的显示器与光标。
//!
//! 快照测试有自己的一套样例（见 `snapshots.rs`，条目名有中英文与长短之分，用来看
//! 截断与对齐），这边只求把面板搭起来，两边的样例不混用。

use super::snapshots::SYSTEM_FILES;
use icondock_core::fake::FakePlatform;
use icondock_core::layout_ops;
use icondock_core::model::{Display, IdGenerator, Layout, Panel, TabBarPos, Target};
use icondock_core::platform::{Monitor, Point, Rect};

/// 12 个路径各不相同的真实系统程序。前 9 项就是快照样例的 [`SYSTEM_FILES`]，
/// 不在这里再抄一遍；后 3 项补齐。路径不同，图标键才各不相同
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

/// 样例布局：顶部标签栏、64 像素档，一个用户分页里放前 `n` 个真实系统程序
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

/// 给假平台一块 1920x1080 的主显示器与屏内光标：`panel::show` 靠它们选显示器落位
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
