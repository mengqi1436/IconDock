//! 关闭请求（Alt+F4 / WM_CLOSE）要走各窗口自己的收尾，不留状态残留。
//!
//! 缺陷：全仓没挂窗口级的 `on_close_requested`，界面库默认处理只藏窗口——
//! 面板的 `PANEL_VISIBLE` 残留 true（hide 在窗口不可见时早退，标志自己好不了），
//! 属性窗口的 `props_ctx` 与弹出物名额残留（`panel_shown` 按 `props_ctx.is_some()`
//! 补名额，残留也不自愈）。测试全部走真实的 `panel::show` 与假平台。

use icondock_core::model::{Settings, Target};
use slint::platform::{WindowAdapter, WindowEvent};
use slint::ComponentHandle;

use super::snapshots::{build_panel, install_platform};
use super::test_support::{give_monitor_and_cursor, layout_with};
use crate::app::ShowSource;
use crate::geometry::JsonGeometryStore;
use crate::panel::{action_for, panel_visible, PanelAction};

/// 布局里第一个文件类条目的 id（属性窗口只对有显示设置的条目开）。
fn first_file_entry_id() -> Option<String> {
    super::dispatch(|st| {
        st.layout
            .entries
            .iter()
            .find(|(_, entry)| {
                st.layout
                    .targets
                    .get(&entry.target)
                    .is_some_and(|target| matches!(target, Target::File { .. }))
            })
            .map(|(id, _)| id.clone())
    })
    .flatten()
}

#[test]
fn 关闭请求走各窗口的收尾() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    give_monitor_and_cursor(&platform);
    let store = JsonGeometryStore::new(dir.path());

    // 面板：关闭请求后窗口不可见，可见性标志回到 false——否则热键切换与
    // 更新检查器都以为面板还开着，热键会把"显示"误判成"收起"
    crate::panel::show(&app, platform.as_ref(), &store, ShowSource::Startup);
    assert!(panel_visible(), "panel::show 之后可见性标志应为 true");
    app.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!app.window().is_visible(), "关闭请求后面板窗口应不可见");
    assert!(
        !panel_visible(),
        "关闭请求后可见性标志应回到 false，不得残留 true"
    );
    assert_eq!(
        action_for(ShowSource::Hotkey, panel_visible()),
        PanelAction::Show,
        "标志回到 false 后，热键对这次唤出应当是\"显示\"而不是\"收起\""
    );

    // 属性窗口：关闭请求要走 close_properties，props_ctx 与弹出物名额一起收
    let entry_id = first_file_entry_id().expect("布局里应有文件类条目");
    super::dispatch(|st| st.open_properties(&entry_id));
    assert!(
        windows.props.window().is_visible(),
        "open_properties 之后属性窗口应可见"
    );
    windows
        .props
        .window()
        .dispatch_event(WindowEvent::CloseRequested);
    assert!(
        !windows.props.window().is_visible(),
        "关闭请求后属性窗口应不可见"
    );
    let (ctx_none, popup_free) =
        super::dispatch(|st| (st.props_ctx.is_none(), !st.popups.has_popup_open()))
            .expect("状态应已就绪");
    assert!(ctx_none, "属性窗口收尾应清掉 props_ctx，不留上下文残留");
    assert!(popup_free, "属性窗口收尾应归还弹出物名额");

    // 添加窗口：同构，走 close_add_window
    super::dispatch(|st| st.open_add_window());
    assert!(
        windows.add.window().is_visible(),
        "open_add_window 之后添加窗口应可见"
    );
    windows
        .add
        .window()
        .dispatch_event(WindowEvent::CloseRequested);
    assert!(
        !windows.add.window().is_visible(),
        "关闭请求后添加窗口应不可见"
    );
    let popup_free = super::dispatch(|st| !st.popups.has_popup_open()).expect("状态应已就绪");
    assert!(popup_free, "添加窗口收尾应归还弹出物名额");
}

#[test]
fn 借用被占时的关闭请求被拒绝而不留残留() {
    install_platform();
    let dir = tempfile::tempdir().expect("建临时目录不应失败");
    let (app, windows, platform) =
        build_panel(dir.path(), &layout_with(3), &Settings::default(), &[]);
    give_monitor_and_cursor(&platform);
    let store = JsonGeometryStore::new(dir.path());

    let props = windows.props.clone();
    let add = windows.add.clone();

    // 先走一次真实的 show：弹出物计数被 panel_shown 重置成已知起点
    crate::panel::show(&app, platform.as_ref(), &store, ShowSource::Startup);

    // 属性窗口：借用被占时收到关闭请求，回调不得借状态（会 panic），
    // 只能拒绝这次关闭：窗口留着，收尾什么都不动
    let entry_id = first_file_entry_id().expect("布局里应有文件类条目");
    super::dispatch(|st| st.open_properties(&entry_id));
    assert!(props.window().is_visible(), "属性窗口应已打开");
    let kept = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::dispatch(|_st| {
            props.window().dispatch_event(WindowEvent::CloseRequested);
        });
    }));
    assert!(kept.is_ok(), "借用被占时的属性窗口关闭请求不应 panic");
    assert!(
        props.window().is_visible(),
        "被拒绝的关闭请求应保持属性窗口可见（KeepWindowShown）"
    );
    let (ctx_still, popup_still) =
        super::dispatch(|st| (st.props_ctx.is_some(), st.popups.has_popup_open()))
            .expect("状态应已就绪");
    assert!(ctx_still, "被拒绝的关闭请求不得清掉 props_ctx");
    assert!(popup_still, "被拒绝的关闭请求不得归还弹出物名额");

    // 借用释放后再发一次：这次借得到，正常走收尾
    props.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!props.window().is_visible(), "第二次关闭请求应把窗口关掉");
    let (ctx_gone, popup_free) =
        super::dispatch(|st| (st.props_ctx.is_none(), !st.popups.has_popup_open()))
            .expect("状态应已就绪");
    assert!(ctx_gone, "正常收尾应清掉 props_ctx");
    assert!(popup_free, "正常收尾应归还弹出物名额");

    // 添加窗口：同构
    super::dispatch(|st| st.open_add_window());
    assert!(add.window().is_visible(), "添加窗口应已打开");
    let kept = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::dispatch(|_st| {
            add.window().dispatch_event(WindowEvent::CloseRequested);
        });
    }));
    assert!(kept.is_ok(), "借用被占时的添加窗口关闭请求不应 panic");
    assert!(
        add.window().is_visible(),
        "被拒绝的关闭请求应保持添加窗口可见"
    );
    let popup_still = super::dispatch(|st| st.popups.has_popup_open()).expect("状态应已就绪");
    assert!(popup_still, "被拒绝的关闭请求不得归还弹出物名额");

    add.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!add.window().is_visible(), "第二次关闭请求应把窗口关掉");
    let popup_free = super::dispatch(|st| !st.popups.has_popup_open()).expect("状态应已就绪");
    assert!(popup_free, "正常收尾应归还弹出物名额");
}
