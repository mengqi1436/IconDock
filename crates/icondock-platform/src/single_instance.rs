//! 单实例：第二次启动时不产生第二个常驻进程，而是让已经运行的那个显示面板。
//!
//! 实现对应方案 7.4：命名互斥体保证唯一；第二个实例用 `FindWindowW` 找到第一个
//! 实例的 message-only 窗口（类名 `IconDockMessageWindow`），发一条自定义消息，
//! 第一个实例的窗口过程里回调界面层。

use std::cell::Cell;

use core::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, ERROR_CLASS_ALREADY_EXISTS,
    ERROR_SUCCESS, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GetWindowLongPtrW, PostMessageW,
    RegisterClassW, SetWindowLongPtrW, CREATESTRUCTW, GWLP_USERDATA, HWND_MESSAGE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_NCCREATE, WM_NCDESTROY, WNDCLASSW,
};

use crate::util::win32_error_message;
use icondock_core::platform::{PlatformError, PlatformResult};

/// 第二个实例请求第一个实例显示面板的消息。
const WM_SHOW_PANEL: u32 = WM_APP + 1;

/// message-only 窗口的类名，`acquire_single_instance` 靠它找到第一个实例。
const WINDOW_CLASS: PCWSTR = w!("IconDockMessageWindow");

thread_local! {
    /// 窗口过程是否已经接管了回调指针。建窗失败时要靠它判断该不该由调用方回收回调。
    static CALLBACK_OWNED_BY_WINDOW: Cell<bool> = const { Cell::new(false) };
}

/// 持有它期间本进程是唯一实例，放下时释放互斥体。
#[derive(Debug)]
pub struct SingleInstanceGuard {
    /// 命名互斥体句柄，进程存活期间持有
    handle: HANDLE,
}

// 只传句柄值到别的线程，不做任何窗口操作，Send 是安全的
unsafe impl Send for SingleInstanceGuard {}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        // 安全性：handle 只在创建时获得一次，Drop 恰好执行一次
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// 尝试成为唯一实例。成功返回 `Some`。已经有别的实例在运行时，向它发出"显示面板"
/// 的请求并返回 `None`，调用方应当直接退出。
pub fn acquire_single_instance() -> PlatformResult<Option<SingleInstanceGuard>> {
    // 安全性：CreateMutexW 返回后立即 GetLastError 判断互斥体是否已存在
    unsafe {
        // "互斥体已存在"是靠 GetLastError 判断的，先清零。
        // 新建成功时系统不承诺把错误码设成 0，上一次调用留下的值不能拿来当依据
        SetLastError(ERROR_SUCCESS);
        let handle = CreateMutexW(None, false, w!("Local\\IconDock.SingleInstance"))
            .map_err(|e| PlatformError::System(format!("创建单实例互斥体失败：{e}")))?;

        // 互斥体已存在：说明已有实例在运行
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            // 通知第一个实例显示面板；找不到它的窗口（比如它还没建好）就静默退出。
            // 第一个实例的窗口是 message-only 的，不在常规顶层窗口之列，
            // 必须把父窗口限定为 HWND_MESSAGE 才找得到（FindWindowW 会漏掉它）
            if let Ok(target) =
                FindWindowExW(Some(HWND_MESSAGE), None, WINDOW_CLASS, PCWSTR::null())
            {
                let _ = PostMessageW(Some(target), WM_SHOW_PANEL, WPARAM(0), LPARAM(0));
            }
            return Ok(None);
        }
        Ok(Some(SingleInstanceGuard { handle }))
    }
}

/// 在界面线程上监听别的实例发来的"显示面板"请求，收到时在界面线程上调用回调。
/// 调用方必须在这个线程上运行消息循环。放下时销毁窗口。
#[derive(Debug)]
pub struct ShowRequestListener {
    /// message-only 窗口句柄
    hwnd: isize,
}

// 句柄值本身可以跨线程传递；窗口过程只在创建线程（界面线程）上被调用
unsafe impl Send for ShowRequestListener {}

impl ShowRequestListener {
    /// 监听窗口的 Win32 句柄。它是隐藏的 message-only 窗口，常驻到放下为止，
    /// 适合作为其他窗口的属主（微软任务栏文档：可见窗口以隐藏窗口为属主时，
    /// 任务栏不给它安排按钮）
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    pub fn new(on_show: Box<dyn Fn() + Send>) -> PlatformResult<Self> {
        // 安全性：注册类与建窗的参数都指向静态数据或本函数持有的堆内存
        unsafe {
            let hinstance = GetModuleHandleW(None)
                .map_err(|e| PlatformError::System(format!("获取模块句柄失败：{e}")))?;

            // 返回 0 表示失败；类已注册（上一次创建过）不算错，直接复用
            let class = WNDCLASSW {
                lpfnWndProc: Some(show_window_proc),
                lpszClassName: WINDOW_CLASS,
                hInstance: hinstance.into(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let err = windows::Win32::Foundation::GetLastError();
                if err != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(PlatformError::System(format!(
                        "注册消息窗口类失败：{}",
                        win32_error_message(err)
                    )));
                }
            }

            // 回调放进堆，WM_NCCREATE 时把指针存到 GWLP_USERDATA，窗口过程里取回。
            // 从这里开始，回调归谁回收要看窗口过程有没有接管：建窗如果在发出过
            // 创建消息之后失败，系统会销毁半成品窗口并发 WM_NCDESTROY，回调在那里
            // 就已经回收了，下面不能再回收一次
            CALLBACK_OWNED_BY_WINDOW.with(|owned| owned.set(false));
            let callback = Box::into_raw(Box::new(on_show));
            let result = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WINDOW_CLASS,
                w!("IconDock"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance.into()),
                Some(callback as *const c_void),
            );
            let hwnd = match result {
                Ok(hwnd) => hwnd,
                Err(e) => {
                    if !CALLBACK_OWNED_BY_WINDOW.with(Cell::get) {
                        drop(Box::from_raw(callback));
                    }
                    return Err(PlatformError::System(format!("创建消息窗口失败：{e}")));
                }
            };
            Ok(Self {
                hwnd: hwnd.0 as isize,
            })
        }
    }
}

impl Drop for ShowRequestListener {
    fn drop(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        // 安全性：DestroyWindow 要求在创建窗口的线程上调用（界面线程 Drop，
        // 由应用层保证）；窗口过程此时仍能安全访问回调指针
        unsafe {
            let _ = DestroyWindow(HWND(self.hwnd as _));
        }
        self.hwnd = 0;
    }
}

/// message-only 窗口的过程：`WM_NCCREATE` 时收下回调指针，收到显示请求时调用回调，
/// `WM_NCDESTROY`（窗口销毁的最后一条消息）时回收回调。
unsafe extern "system" fn show_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // CREATESTRUCTW 的 lpCreateParams 就是 CreateWindowExW 传进来的回调指针。
        // 从这一刻起回调归窗口过程所有，由 WM_NCDESTROY 负责回收
        CALLBACK_OWNED_BY_WINDOW.with(|owned| owned.set(true));
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCDESTROY {
        // 收回回调并清空槽位，销毁过程中的后续消息不会再碰到悬垂指针
        let callback = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Box<dyn Fn() + Send>;
        if !callback.is_null() {
            drop(Box::from_raw(callback));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_SHOW_PANEL {
        let callback = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Box<dyn Fn() + Send>;
        if !callback.is_null() {
            (*callback)();
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
