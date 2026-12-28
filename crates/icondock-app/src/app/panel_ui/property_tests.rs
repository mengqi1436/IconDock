//! 面板交互不变量属性测试与反例回归。

use icondock_core::layout_ops;
use icondock_core::model::{Settings, Target};
use slint::Model;

use super::snapshots::{build_panel, install_platform};
use super::test_support::layout_with;
use super::RenameCtx;

#[test]
fn 重命名条目后立即按新名命中搜索且应用库与添加窗口同步() {
    install_platform();
    let dir = tempfile::tempdir().unwrap();
    let layout = layout_with(1);
    let entry_id = layout.tabs[0].entries[0].clone();
    let target_id = layout.entries[&entry_id].target.clone();
    let (_app, _windows, _platform) = build_panel(dir.path(), &layout, &Settings::default(), &[]);

    super::dispatch(|st| {
        st.open_add_window();
        assert!(st.add_open());
        st.rename_ctx = Some(RenameCtx::Entry(entry_id.clone()));
        st.apply_rename("重命名新词XYZ".into());
        assert!(st.library.iter().any(|item| item.name == "重命名新词XYZ"));

        st.handle_query("重命名新词XYZ");
        assert_eq!(
            st.hits_library_index.len(),
            1,
            "重命名后按新名应立即搜到该条目"
        );
        assert_eq!(
            st.hits_model.row_data(0).unwrap().name.as_str(),
            "重命名新词XYZ"
        );

        st.handle_query("程序 0");
        assert!(
            st.hits_library_index.is_empty(),
            "重命名后旧名字不应再命中原条目"
        );

        // 添加窗口行里的 cell.index 是筛选后位置，经 add_shown 必须映射回同一目标
        let mut found_cell = None;
        for row in 0..st.add_rows_model.row_count() {
            let row = st.add_rows_model.row_data(row).unwrap();
            for col in 0..row.cells.row_count() {
                let cell = row.cells.row_data(col).unwrap();
                if cell.name.as_str() == "重命名新词XYZ" {
                    found_cell = Some(cell);
                }
            }
        }
        let cell = found_cell.expect("添加窗口应显示新名字");
        let lib_index = st.add_shown[cell.index as usize];
        assert_eq!(
            st.library[lib_index].id.as_deref(),
            Some(target_id.as_str())
        );
        assert_eq!(st.library[lib_index].name, "重命名新词XYZ");

        // 重命名后把同一目标（默认 display）再加进另一分页，不分裂目标、改名仍全局一致
        let t2 = layout_ops::create_tab(&mut st.layout, &mut st.ids);
        layout_ops::add_target_to_tab(
            &mut st.layout,
            &t2,
            &Target::File {
                path: r"C:\Windows\explorer.exe".into(),
                display: Default::default(),
            },
            &mut st.ids,
        )
        .unwrap();
        st.rebuild_library();
        let key = st.layout.targets[&target_id].identity_key();
        assert_eq!(
            st.library
                .iter()
                .filter(|i| i.target.identity_key() == key)
                .count(),
            1,
            "重命名后再次添加同一目标不应在应用库拆成两条"
        );
    })
    .unwrap();
}

#[test]
fn 菜单动作分派属性与上下文隔离及工具勾选顺序不变量() {
    use super::menus::{action, blank_menu_action, tool_menu_action};
    use super::MenuCtx;
    use icondock_core::model::SystemTool;

    install_platform();
    let dir = tempfile::tempdir().unwrap();
    let layout = layout_with(2);
    let entry_id = layout.tabs[0].entries[0].clone();
    let (_app, _windows, _platform) = build_panel(dir.path(), &layout, &Settings::default(), &[]);

    // Rust 模型与 tab_menu_model 生成的编号也互不串派
    super::dispatch(|st| {
        st.sync_tab_menu_model(true);
        assert_eq!(st.tab_menu_model.row_count(), 18);
        for i in 0..st.tab_menu_model.row_count() {
            let row = st.tab_menu_model.row_data(i).unwrap();
            if row.line {
                assert_eq!(row.action, 0);
            } else if row.action < action::TOOL_TOGGLE_FIRST {
                assert_eq!(blank_menu_action(row.action), None);
                assert_eq!(tool_menu_action(row.action), None);
            } else {
                assert!(tool_menu_action(row.action).is_some());
                assert_eq!(blank_menu_action(row.action), None);
            }
        }

        let mut state = 0xBEEF_2026u64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        for _ in 0..300 {
            let ctx = match next() % 4 {
                0 => MenuCtx::Entry(entry_id.clone()),
                1 => MenuCtx::Tab(0),
                2 => MenuCtx::Tab(1),
                _ => MenuCtx::Blank,
            };
            st.menu_ctx = ctx;
            let before_tools = st.settings.enabled_tools.clone();
            let before_layout = st.layout.clone();
            match next() % 3 {
                0 => {
                    // 工具勾选项：不看 menu_ctx，只切目标工具，其它工具勾选与相对顺序不变
                    let idx = (next() % 15) as i32;
                    let act = action::TOOL_TOGGLE_FIRST + idx;
                    let tool = SystemTool::ALL[idx as usize];
                    st.menu_action(act);
                    assert_eq!(
                        st.settings.is_tool_enabled(tool),
                        !before_tools.contains(&tool)
                    );
                    let strip = |v: &[SystemTool]| -> Vec<SystemTool> {
                        v.iter().copied().filter(|t| *t != tool).collect()
                    };
                    assert_eq!(
                        strip(&st.settings.enabled_tools),
                        strip(&before_tools),
                        "其它工具相对顺序不变"
                    );
                    assert_eq!(st.layout, before_layout, "工具勾选不改布局文件数据");
                }
                1 => {
                    // 空白菜单动作不看 menu_ctx：即使停在 Entry/Tab 上下文也不串到条目或标签动作
                    match [
                        action::BLANK_ADD,
                        action::BLANK_SORT_BY_NAME,
                        action::BLANK_NEW_TAB,
                    ][(next() % 3) as usize]
                    {
                        action::BLANK_ADD => {
                            st.menu_action(action::BLANK_ADD);
                            assert!(st.add_open());
                            st.close_add_window();
                        }
                        action::BLANK_SORT_BY_NAME => {
                            st.menu_action(action::BLANK_SORT_BY_NAME);
                            assert_eq!(st.layout.tabs.len(), before_layout.tabs.len());
                            assert_eq!(st.settings.enabled_tools, before_tools);
                        }
                        _ => {
                            st.menu_action(action::BLANK_NEW_TAB);
                            assert_eq!(st.layout.tabs.len(), before_layout.tabs.len() + 1);
                            assert_eq!(st.settings.enabled_tools, before_tools);
                        }
                    }
                }
                _ => {
                    // 三个菜单都不认领的编号：任何上下文下都无副作用
                    let unknown =
                        [0, 15, 16, 17, 18, 19, 20, 25, 29, 30, 46, 47, 99][(next() % 13) as usize];
                    assert_eq!(blank_menu_action(unknown), None);
                    assert_eq!(tool_menu_action(unknown), None);
                    st.menu_action(unknown);
                    assert_eq!(st.layout, before_layout);
                    assert_eq!(st.settings.enabled_tools, before_tools);
                }
            }
        }
        st.close_add_window();
    })
    .unwrap();
}
