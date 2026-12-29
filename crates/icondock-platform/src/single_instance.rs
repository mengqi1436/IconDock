//! 单实例：靠命名互斥体保证只跑一个进程；第二个实例启动时给第一个实例发消息让它显示面板。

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
    handle: HANDLE,
}

// 只跨线程传递句柄值，不跨线程操作窗口，所以可以 Send
unsafe impl Send for SingleInstanceGuard {}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// 尝试成为唯一实例。成功返回 `Some`。已经有别的实例在运行时，向它发出"显示面板"
/// 的请求并返回 `None`，调用方应当直接退出。
pub fn acquire_single_instance() -> PlatformResult<Option<SingleInstanceGuard>> {
    unsafe {
        // 靠 GetLastError 判断互斥体是不是已存在，必须先清零：新建成功时系统不保证把错误码清 0
        SetLastError(ERROR_SUCCESS);
        let handle = CreateMutexW(None, false, w!("Local\\IconDock.SingleInstance"))
            .map_err(|e| PlatformError::System(format!("创建单实例互斥体失败：{e}")))?;

        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            // message-only 窗口不算普通顶层窗口，FindWindowW 找不到它，
            // 必须用 FindWindowExW 并把父窗口指定为 HWND_MESSAGE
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
    hwnd: isize,
}

// 只跨线程传句柄值，窗口过程仍只在创建它的界面线程上执行
unsafe impl Send for ShowRequestListener {}

impl ShowRequestListener {
    /// 隐藏的 message-only 窗口句柄。拿它当其他可见窗口的属主，任务栏就不会给这些窗口显示按钮。
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    pub fn new(on_show: Box<dyn Fn() + Send>) -> PlatformResult<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)
                .map_err(|e| PlatformError::System(format!("获取模块句柄失败：{e}")))?;

            // 窗口类已注册过就直接复用，不算失败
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

            // 回调指针在 WM_NCCREATE 时交给窗口保管。注意：如果 CreateWindowExW 中途失败，
            // 系统可能已经发过 WM_NCCREATE 再销毁半成品窗口（触发 WM_NCDESTROY 回收回调），
            // 所以这里要用标记确认没人回收过才自己释放，否则双重释放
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
        // DestroyWindow 必须在创建窗口的界面线程上调用
        unsafe {
            let _ = DestroyWindow(HWND(self.hwnd as _));
        }
        self.hwnd = 0;
    }
}

unsafe extern "system" fn show_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        CALLBACK_OWNED_BY_WINDOW.with(|owned| owned.set(true));
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCDESTROY {
        // 回收后把槽位清零，防止后续消息用到已释放的指针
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
