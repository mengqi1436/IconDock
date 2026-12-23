//! COM 初始化辅助。
//!
//! 契约类型是 `Send + Sync`，平台方法可能在后台线程上被调用，而 shell 相关的
//! COM 对象（`IShellLinkW`、`IShellItemImageFactory`、AppsFolder 枚举）需要线程
//! 先初始化 COM。每个用到 COM 的入口都包一层 [`with_com`]，离开时配对清理。

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// 在 COM 已初始化的上下文里执行 `f`。
///
/// - 返回 `S_OK` / `S_FALSE`：本线程刚被我们初始化，离开前 `CoUninitialize` 配对。
/// - 返回 `RPC_E_CHANGED_MODE`：线程已经是多线程套间（比如别的基础库先初始化过），
///   直接继续，不撤销——撤销会破坏别人的初始化。
pub(crate) fn with_com<T>(f: impl FnOnce() -> T) -> T {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // S_OK(0) 与 S_FALSE(1) 都表示调用成功，两种情况都要配对 CoUninitialize
    let need_uninitialize = hr.0 == 0 || hr.0 == 1;
    let result = f();
    if need_uninitialize {
        unsafe { CoUninitialize() };
    }
    result
}
