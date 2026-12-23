//! IconDock 入口。M0 骨架只确认工具链与 Slint 能编译、链接。托盘、热键、面板显隐在 M3。

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    App::new()?.run()
}
