//! COM 初始化辅助：shell 相关的 COM 对象要求所在线程先初始化 COM，后台线程也不例外。

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// 在当前线程初始化 COM（单线程套间）后执行 `f`。
///
/// 返回 `RPC_E_CHANGED_MODE` 说明线程早已被别的库按多线程套间初始化过：直接接着用，
/// 且绝不能调 `CoUninitialize`，否则会把别人的 COM 环境拆掉。
pub(crate) fn with_com<T>(f: impl FnOnce() -> T) -> T {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // S_OK(0) 和 S_FALSE(1) 都算初始化成功（S_FALSE 表示之前已初始化），退出前都要配对清理
    let need_uninitialize = hr.0 == 0 || hr.0 == 1;
    let result = f();
    if need_uninitialize {
        unsafe { CoUninitialize() };
    }
    result
}
