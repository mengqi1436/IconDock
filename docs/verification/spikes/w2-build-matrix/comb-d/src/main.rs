slint::include_modules!();

fn main() {
    let win = MainWindow::new().unwrap();
    win.hide().unwrap();
    win.show().unwrap();
    // 本探针只验证编译与链接，故意不进入事件循环，绝不运行 GUI。
}
