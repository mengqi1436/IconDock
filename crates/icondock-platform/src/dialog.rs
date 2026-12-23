//! 系统的"打开文件"与"选择文件夹"对话框。
//!
//! 两个入口都是模态的：必须在界面线程上调用，期间这个线程由对话框自己的消息循环接管。
//! 对话框的所有者取当前前台窗口，从面板上弹出来时就是面板，所以关掉对话框后前台
//! 回到面板，不会顺带触发面板的失焦隐藏。

use std::path::PathBuf;

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, FILEOPENDIALOGOPTIONS, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use icondock_core::platform::{PlatformError, PlatformResult};

use crate::com::with_com;
use crate::util::pwstr_to_string;

/// 用户点"取消"时 `Show` 返回的错误码，也就是 `HRESULT_FROM_WIN32(ERROR_CANCELLED)`
const HRESULT_CANCELLED: HRESULT = HRESULT((0x8007_0000u32 | ERROR_CANCELLED.0) as i32);

/// 弹出"打开文件"对话框。`filter` 的写法见契约里 `Platform::pick_file`。
pub(crate) fn pick_file(filter: &str) -> PlatformResult<Option<PathBuf>> {
    let pairs = parse_filter(filter);
    let names: Vec<Vec<u16>> = pairs.iter().map(|(name, _)| to_wide(name)).collect();
    let specs: Vec<Vec<u16>> = pairs.iter().map(|(_, spec)| to_wide(spec)).collect();
    show_dialog(
        &names,
        &specs,
        FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST,
    )
}

/// 弹出"选择文件夹"对话框。
pub(crate) fn pick_folder() -> PlatformResult<Option<PathBuf>> {
    show_dialog(
        &[],
        &[],
        FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_PICKFOLDERS,
    )
}

/// 把 `说明|*.exe;*.lnk|说明|*.*` 拆成（说明, 模式）对。
///
/// 段数不是偶数，或者有一段的说明或模式是空白，就返回空表，对话框不过滤。
/// 过滤器是写死在代码里的，写错时宁可让用户看到全部文件，也不让功能整个不可用。
fn parse_filter(filter: &str) -> Vec<(String, String)> {
    let parts: Vec<&str> = filter.split('|').collect();
    if parts.len() < 2 || !parts.len().is_multiple_of(2) {
        return Vec::new();
    }
    let pairs: Vec<(String, String)> = parts
        .chunks(2)
        .map(|pair| (pair[0].to_owned(), pair[1].to_owned()))
        .collect();
    if pairs
        .iter()
        .any(|(name, spec)| name.trim().is_empty() || spec.trim().is_empty())
    {
        return Vec::new();
    }
    pairs
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 带着给定的过滤器弹出对话框。两个切片等长，都为空时不过滤。
fn show_dialog(
    names: &[Vec<u16>],
    specs: &[Vec<u16>],
    extra_options: FILEOPENDIALOGOPTIONS,
) -> PlatformResult<Option<PathBuf>> {
    with_com(|| {
        // 安全性：COM 对象在已初始化 COM 的线程上创建并在同一线程使用；
        // 过滤器的宽字符串在 show_dialog 返回前一直有效
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| PlatformError::System(format!("无法创建文件对话框：{e}")))?;
            // 在默认选项上追加，保留系统默认的"不改变当前目录"
            let options = dialog.GetOptions().unwrap_or_default() | extra_options;
            dialog
                .SetOptions(options)
                .map_err(|e| PlatformError::System(format!("无法设置文件对话框选项：{e}")))?;

            let filter_specs: Vec<COMDLG_FILTERSPEC> = names
                .iter()
                .zip(specs)
                .map(|(name, spec)| COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(spec.as_ptr()),
                })
                .collect();
            if !filter_specs.is_empty() {
                dialog
                    .SetFileTypes(&filter_specs)
                    .map_err(|e| PlatformError::System(format!("无法设置文件类型过滤：{e}")))?;
                dialog
                    .SetFileTypeIndex(1)
                    .map_err(|e| PlatformError::System(format!("无法选中第一个文件类型：{e}")))?;
            }

            let foreground = GetForegroundWindow();
            let owner = (!foreground.is_invalid()).then_some(foreground);
            if let Err(error) = dialog.Show(owner) {
                if error.code() == HRESULT_CANCELLED {
                    return Ok(None);
                }
                return Err(PlatformError::System(format!("文件对话框出错了：{error}")));
            }

            let item: IShellItem = dialog
                .GetResult()
                .map_err(|e| PlatformError::System(format!("没有拿到选中的结果：{e}")))?;
            // 安全性：返回的字符串由系统分配，转成 String 之后立即 CoTaskMemFree
            let name = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|e| PlatformError::System(format!("无法读取选中项的路径：{e}")))?;
            let path = pwstr_to_string(name);
            CoTaskMemFree(Some(name.as_ptr() as *const core::ffi::c_void));
            Ok(Some(PathBuf::from(path)))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_splits_into_name_and_pattern_pairs() {
        assert_eq!(
            parse_filter("程序|*.exe;*.lnk|所有文件|*.*"),
            vec![
                ("程序".to_owned(), "*.exe;*.lnk".to_owned()),
                ("所有文件".to_owned(), "*.*".to_owned()),
            ]
        );
        // 说明里的空格与竖线两侧的空白原样保留，显示出来就是用户看到的样子
        assert_eq!(
            parse_filter(" 图标文件 |*.ico;*.png"),
            [(" 图标文件 ".to_owned(), "*.ico;*.png".to_owned())]
        );
    }

    #[test]
    fn malformed_filter_means_no_filtering() {
        for filter in [
            "",                    // 空
            "*.exe",               // 没有说明
            "程序|*.exe|所有文件", // 段数是奇数
            "|*.exe",              // 说明是空白
            "程序|",               // 模式是空白
            "程序|   ",            // 模式只有空白
        ] {
            assert!(parse_filter(filter).is_empty(), "过滤器 {filter:?}");
        }
    }

    #[test]
    fn cancelled_code_matches_the_documented_value() {
        // 0x800704C7 是 ERROR_CANCELLED(1223) 换算成的 HRESULT
        assert_eq!(HRESULT_CANCELLED, HRESULT(0x800704C7u32 as i32));
    }
}
