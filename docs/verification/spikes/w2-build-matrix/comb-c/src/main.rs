slint::include_modules!();

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

fn main() {
    let win = MainWindow::new().unwrap();
    win.hide().unwrap();
    win.show().unwrap();

    // windows crate：真实调用一次 DWM API，确保 Dwmapi.dll 导入被链接进产物。
    let value: i32 = 1;
    let hwnd = unsafe { GetForegroundWindow() };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const i32 as *const core::ffi::c_void,
            core::mem::size_of::<i32>() as u32,
        );
    }

    // global-hotkey 0.11 API：Manager::new() 无参数，快捷键通过 register() 注册，
    // HotKey::new(mods: Option<Modifiers>, key: Code)。
    let manager = GlobalHotKeyManager::new().unwrap();
    manager
        .register(HotKey::new(Some(Modifiers::CONTROL), Code::KeyQ))
        .unwrap();
    // 只验证编译链接，不进入事件循环；直接泄漏避免析构路径产生副作用。
    std::mem::forget(manager);
}
