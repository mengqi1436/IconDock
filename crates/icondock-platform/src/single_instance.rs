//! 单实例：第二次启动时不产生第二个常驻进程，而是让已经运行的那个显示面板。
//!
//! M0 骨架阶段都返回"未实现"，由 M2 填充。

use icondock_core::platform::{PlatformError, PlatformResult};

/// 持有它期间本进程是唯一实例，放下时释放。
#[derive(Debug)]
pub struct SingleInstanceGuard {
    _private: (),
}

/// 尝试成为唯一实例。成功返回 `Some`。已经有别的实例在运行时，向它发出"显示面板"的
/// 请求并返回 `None`，调用方应当直接退出。
pub fn acquire_single_instance() -> PlatformResult<Option<SingleInstanceGuard>> {
    Err(PlatformError::Unsupported("尚未实现：单实例".to_owned()))
}

/// 在界面线程上监听别的实例发来的"显示面板"请求，收到时在界面线程上调用回调。
/// 调用方必须在这个线程上运行消息循环。放下时停止监听。
#[derive(Debug)]
pub struct ShowRequestListener {
    _private: (),
}

impl ShowRequestListener {
    pub fn new(_on_show: Box<dyn Fn() + Send>) -> PlatformResult<Self> {
        Err(PlatformError::Unsupported(
            "尚未实现：单实例监听".to_owned(),
        ))
    }
}
