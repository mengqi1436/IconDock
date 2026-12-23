// W1 能力验证：只编译不运行。覆盖 show/hide/set_position/set_size、VecModel、
// on_winit_window_event(Focused)、raw-window-handle 取 HWND、BackendSelector。

use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ModelRc, VecModel};
use std::rc::Rc;

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 渲染器选择：强制 winit + femtovg（GPU 失败时 winit 后端自动回退软件渲染）
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .select()?;

    let panel = PanelWindow::new()?;

    // VecModel 驱动的图标网格
    let model = Rc::new(VecModel::from(vec![IconEntry {
        name: "demo".into(),
        icon: slint::Image::load_from_path(std::path::Path::new("icon.png"))?,
    }]));
    panel.set_icons(ModelRc::from(model.clone()));

    // 从内存 RGBA 创建 Image（图标缓存加载方式）
    let rgba = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(1, 1);
    let mem_image = slint::Image::from_rgba8(rgba);
    let _ = mem_image;

    // 失焦事件：winit 原生 WindowEvent::Focused
    panel.window().on_winit_window_event(|_window, event| {
        if let slint::winit_030::winit::event::WindowEvent::Focused(focused) = event {
            let _ = focused;
            // 回调在事件循环线程执行，直接改 UI 状态是安全的
        }
        EventResult::Propagate
    });

    // 拿 HWND：raw-window-handle-06（window_handle() 直接返回 WindowHandle，
    // 通过 HasWindowHandle trait 访问；窗口须已创建——通常在 show() 之后）
    use raw_window_handle::HasWindowHandle as _;
    let _hwnd: *mut core::ffi::c_void = panel
        .window()
        .window_handle()
        .window_handle()
        .ok()
        .map(|handle| match handle.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(win) => {
                win.hwnd.get() as *mut core::ffi::c_void
            }
            _ => std::ptr::null_mut(),
        })
        .unwrap_or(std::ptr::null_mut());

    // 窗口位置与尺寸（逻辑像素，内部按 scale_factor 换算物理像素）
    panel.window().set_position(slint::WindowPosition::Logical(slint::LogicalPosition::new(
        100.0, 80.0,
    )));
    panel.window().set_size(slint::WindowSize::Logical(slint::LogicalSize::new(480.0, 320.0)));
    let _sf: f32 = panel.window().scale_factor();
    let _pos = panel.window().position();
    let _size = panel.window().size();

    // 托盘组件：独立实例化（与窗口不共享全局单例）
    let tray = DockTray::new()?;
    tray.on_quit(|| {
        slint::quit_event_loop().ok();
    });

    panel.on_quit_app(|| {
        slint::quit_event_loop().ok();
    });
    let panel_weak = panel.as_weak();
    panel.on_hide_panel(move || {
        // 隐藏后 run_event_loop 继续运行（托盘仍可见）
        if let Some(p) = panel_weak.upgrade() {
            let _ = p.window().hide();
        }
    });

    panel.show()?;
    let _tray_keepalive = tray; // 保持托盘实例存活
    // 常驻托盘场景直接用 run_event_loop：可见托盘会让循环保持运行
    slint::run_event_loop()?;
    Ok(())
}
