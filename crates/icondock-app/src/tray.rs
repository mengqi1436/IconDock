//! 托盘：左键单击打开面板，右键菜单里放"退出"（方案 4.9）。
//! 菜单里其余条目与气泡通知（热键占用、更新进度、上次异常退出）由后续里程碑实现。
//!
//! 设置里可以关掉托盘图标（`Settings::tray_icon`）：关掉就是把这个组件放掉，图标随之
//! 从通知区域移除；再打开就重新创建。程序常驻不靠它：app::run 用的是
//! `run_event_loop_until_quit`，没有任何窗口和托盘可见时事件循环照样运行。

use std::rc::Rc;

// DockTray::new()、on_tray_clicked、on_quit_requested 都是生成代码的固有方法，不需要 ComponentHandle
use crate::DockTray;

/// 托盘图标。组件句柄必须持有着，放下它图标就没了；两个回调存成共享的，重建图标后还接得上。
///
/// `on_quit` 在用户点右键菜单的"退出 IconDock"时调用，应当让事件循环结束。
pub struct TrayIcon {
    tray: Option<DockTray>,
    on_clicked: Rc<dyn Fn()>,
    on_quit: Rc<dyn Fn()>,
}

impl TrayIcon {
    /// 先不创建图标。显不显示由调用方随后用 [`Self::set_shown`] 按设置决定。
    pub fn new(on_clicked: impl Fn() + 'static, on_quit: impl Fn() + 'static) -> Self {
        Self {
            tray: None,
            on_clicked: Rc::new(on_clicked),
            on_quit: Rc::new(on_quit),
        }
    }

    pub fn is_shown(&self) -> bool {
        self.tray.is_some()
    }

    /// 显示或移除图标，状态没变时什么都不做。创建失败时返回错误，原状态不变。
    pub fn set_shown(&mut self, shown: bool) -> Result<(), slint::PlatformError> {
        if shown == self.is_shown() {
            return Ok(());
        }
        if shown {
            let tray = DockTray::new()?;
            let clicked = Rc::clone(&self.on_clicked);
            let quit = Rc::clone(&self.on_quit);
            tray.on_tray_clicked(move || clicked());
            tray.on_quit_requested(move || quit());
            self.tray = Some(tray);
        } else {
            self.tray = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! 图标资源的检查。两张图都由 `scripts/make-icons.py` 生成（源图已移出仓库、在 git 历史里），
    //! 换图后要重跑它。

    use std::path::Path;

    fn asset(relative: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
    }

    /// 编进 exe 的图标每一档尺寸都要有。缺了的档系统会拿别的档去缩，
    /// 而列表、任务栏、资源管理器的大图标各有各的尺寸，缩出来的多半是糊的
    #[test]
    fn 程序图标各档尺寸齐全() {
        let bytes = std::fs::read(asset("resources/IconDock.ico")).expect("读得到图标文件");
        assert_eq!(
            &bytes[..4],
            &[0, 0, 1, 0],
            "应当是图标文件：保留字 0、类型 1"
        );
        let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        let mut sides = Vec::with_capacity(count);
        for i in 0..count {
            let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
            let side = |byte: u8| if byte == 0 { 256 } else { u16::from(byte) };
            assert_eq!(side(entry[0]), side(entry[1]), "第 {i} 档应当是正方的");
            let (size, offset) = (
                u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize,
                u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize,
            );
            assert!(offset + size <= bytes.len(), "第 {i} 档的数据超出了文件");
            sides.push(side(entry[0]));
        }
        sides.sort_unstable();
        assert_eq!(sides, [16, 20, 24, 32, 40, 48, 64, 256]);
    }

    /// 托盘图得是接近显示尺寸的小图、带透明的圆角：界面库把它原样交给系统，
    /// 换成大图的话每张都占内存，还得靠系统去缩，缩出来是糊的
    #[test]
    fn 托盘图标是透明圆角的小图() {
        let file = std::fs::File::open(asset("ui/icon.png")).expect("读得到托盘图标");
        let mut reader = png::Decoder::new(file).read_info().expect("是合法的 PNG");
        let mut buffer = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buffer).expect("读得出像素");
        assert_eq!(
            (info.width, info.height),
            (32, 32),
            "托盘图标应当是 32 像素见方"
        );
        assert_eq!(info.color_type, png::ColorType::Rgba, "要带透明通道");
        let alpha = |x: usize, y: usize| buffer[(y * info.width as usize + x) * 4 + 3];
        for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert!(alpha(x, y) < 64, "({x},{y}) 在圆角外侧，应当是透明的");
        }
        assert_eq!(alpha(16, 16), 255, "中心应当是实心的");
    }
}
