//! 扫描应用库：开始菜单的用户级与系统级目录，加 `shell:AppsFolder`。
//!
//! 全部写法来自 W3 探针（`docs/verification/spikes/w3-win32-data`）在本机的实测：
//! `SHGetKnownFolderPath(FOLDERID_AppsFolder)` 在本机会失败，取 AppsFolder 要用
//! 解析名 `shell:AppsFolder`，这个回退逻辑保留在这里。
//!
//! 扫描不做任何过滤，"卸载、帮助"等关键词的过滤由 `icondock-core::library` 负责。

use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IBindCtx, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
    BHID_SFObject, FOLDERID_CommonPrograms, FOLDERID_Programs, IEnumIDList, IShellFolder,
    IShellItem, IShellLinkW, SHCreateItemFromParsingName, SHGetKnownFolderPath, ShellLink,
    StrRetToBufW, KF_FLAG_DEFAULT, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS, SHGDN_FORPARSING,
    SHGDN_NORMAL, SLGP_RAWPATH,
};

use crate::com;
use crate::util::{pwstr_to_string, utf16_buf_to_string};
use icondock_core::model::Target;
use icondock_core::platform::{LibrarySource, PlatformError, PlatformResult, ScannedTarget};

/// 扫描应用库。耗时有几百毫秒，调用方应放到后台线程。
pub(crate) fn scan_library() -> PlatformResult<Vec<ScannedTarget>> {
    com::with_com(|| {
        let mut out = Vec::new();

        // 两个开始菜单目录都取不到时才算失败，单个失败跳过对应来源
        let user_dir = known_folder(&FOLDERID_Programs);
        let common_dir = known_folder(&FOLDERID_CommonPrograms);
        if user_dir.is_none() && common_dir.is_none() {
            return Err(PlatformError::System(
                "无法定位开始菜单目录（SHGetKnownFolderPath 失败）".to_owned(),
            ));
        }
        if let Some(dir) = user_dir {
            push_lnk_dir(&dir, LibrarySource::UserStartMenu, &mut out);
        }
        if let Some(dir) = common_dir {
            push_lnk_dir(&dir, LibrarySource::CommonStartMenu, &mut out);
        }

        scan_apps_folder(&mut out)?;
        Ok(out)
    })
}

/// 解析快捷方式的目标路径。返回 `Ok(None)` 表示目标为空（例如 MSI 广告快捷方式）。
pub(crate) fn shortcut_target(path: &Path) -> PlatformResult<Option<PathBuf>> {
    if !path.exists() {
        return Err(PlatformError::NotFound(format!(
            "快捷方式不存在：{}",
            path.display()
        )));
    }
    com::with_com(|| {
        // 安全性：以下 COM 调用只操作传入的路径字符串与本地缓冲
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| PlatformError::System(format!("无法创建快捷方式解析对象：{e}")))?;
            let persist: IPersistFile = link
                .cast()
                .map_err(|e| PlatformError::System(format!("无法获取快捷方式文件接口：{e}")))?;
            let wide = HSTRING::from(path.as_os_str());
            persist.Load(&wide, STGM_READ).map_err(|e| {
                PlatformError::System(format!("无法读取快捷方式 {}：{e}", path.display()))
            })?;
            let mut buf = [0u16; 1024];
            // SLGP_RAWPATH：拿原始目标路径，不做环境变量展开，避免误判存在性
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .map_err(|e| {
                    PlatformError::System(format!("无法解析快捷方式 {}：{e}", path.display()))
                })?;
            let target = utf16_buf_to_string(&buf);
            if target.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PathBuf::from(target)))
            }
        }
    })
}

/// `SHGetKnownFolderPath` 的简单包装，失败返回 `None`（调用方跳过该来源）。
fn known_folder(guid: &windows::core::GUID) -> Option<PathBuf> {
    // 安全性：返回的 PWSTR 由系统分配，用完立即 CoTaskMemFree
    unsafe {
        match SHGetKnownFolderPath(guid, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let path = pwstr_to_string(p);
                CoTaskMemFree(Some(p.as_ptr() as *const core::ffi::c_void));
                if path.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(path))
                }
            }
            Err(_) => None,
        }
    }
}

/// 递归收集目录下的 `.lnk`，每条生成一个 [`ScannedTarget`]。
fn push_lnk_dir(dir: &Path, source: LibrarySource, out: &mut Vec<ScannedTarget>) {
    let mut files = Vec::new();
    walk_lnk(dir, &mut files);
    for path in files {
        // 显示名 = 文件名去掉 .lnk 扩展名
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        out.push(ScannedTarget {
            target: Target::Lnk {
                path: path.to_string_lossy().to_string(),
                display: Default::default(),
            },
            name,
            source,
        });
    }
}

/// 递归收集 `.lnk` 文件路径。不跟随符号链接，避免目录环。
fn walk_lnk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        // 用 symlink_metadata 判断类型，目录符号链接不进入递归
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk_lnk(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

/// 用解析名枚举 `shell:AppsFolder`，只收录解析名含感叹号的打包应用。
fn scan_apps_folder(out: &mut Vec<ScannedTarget>) -> PlatformResult<()> {
    // 安全性：以下全是 shell COM 调用，只写本地缓冲与输出向量
    unsafe {
        // W3 探针实测：FOLDERID_AppsFolder 在本机上 SHGetKnownFolderPath 会失败，
        // 所以直接用等价的解析名
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None::<&IBindCtx>)
                .map_err(|e| {
                    PlatformError::System(format!("无法打开应用列表（AppsFolder）：{e}"))
                })?;
        let folder: IShellFolder = item
            .BindToHandler::<_, IShellFolder>(None::<&IBindCtx>, &BHID_SFObject)
            .map_err(|e| PlatformError::System(format!("无法绑定应用列表：{e}")))?;

        let mut enum_obj: Option<IEnumIDList> = None;
        // EnumObjects 返回 HRESULT，用 .ok() 转成 Result
        folder
            .EnumObjects(
                Default::default(),
                (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32,
                &mut enum_obj,
            )
            .ok()
            .map_err(|e| PlatformError::System(format!("无法枚举应用列表：{e}")))?;
        let Some(enumerator) = enum_obj else {
            return Err(PlatformError::System("应用列表没有返回枚举器".to_owned()));
        };

        let mut display_buf = [0u16; 2048];
        let mut pidls: [*mut ITEMIDLIST; 64] = std::mem::zeroed();
        loop {
            let mut fetched = 0u32;
            // Next 失败或取完（fetched == 0）都结束循环
            if enumerator.Next(&mut pidls, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            for &pidl in &pidls[..fetched as usize] {
                if let Some(scanned) = read_appx_entry(&folder, pidl, &mut display_buf) {
                    out.push(scanned);
                }
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
            }
            if (fetched as usize) < pidls.len() {
                break;
            }
        }
        Ok(())
    }
}

/// 读一个 AppsFolder 子项；只有解析名含 `!` 的打包应用才生成条目。
unsafe fn read_appx_entry(
    folder: &IShellFolder,
    pidl: *mut ITEMIDLIST,
    display_buf: &mut [u16; 2048],
) -> Option<ScannedTarget> {
    // 显示名来自应用清单（比如"计算器"），解析名是 包族名!应用ID
    let name = display_name(folder, pidl, SHGDN_NORMAL, display_buf)?;
    let parsing = display_name(folder, pidl, SHGDN_FORPARSING, display_buf)?;
    // 不含感叹号的是系统注册的其他项（控制面板页等），不收录
    if !parsing.contains('!') {
        return None;
    }
    Some(ScannedTarget {
        target: Target::Appx {
            aumid: parsing,
            display: Default::default(),
        },
        name,
        source: LibrarySource::AppsFolder,
    })
}

/// 取子项的显示名或解析名，失败返回 `None`（跳过该子项）。
unsafe fn display_name(
    folder: &IShellFolder,
    pidl: *mut ITEMIDLIST,
    flag: windows::Win32::UI::Shell::SHGDNF,
    buf: &mut [u16; 2048],
) -> Option<String> {
    let mut strret = STRRET::default();
    if folder.GetDisplayNameOf(pidl, flag, &mut strret).is_err() {
        return None;
    }
    StrRetToBufW(&mut strret, None, buf).ok()?;
    Some(utf16_buf_to_string(buf))
}

/// 图标提取与启动共用的取图路径：快捷方式、文件、文件夹用路径本身，
/// 商店应用要挂 `shell:AppsFolder\` 前缀。网址与系统工具不在其中。
pub(crate) fn shell_item_path(target: &Target) -> Option<String> {
    match target {
        Target::Lnk { path, .. } | Target::File { path, .. } | Target::Folder { path, .. } => {
            Some(path.clone())
        }
        Target::Appx { aumid, .. } => Some(format!("shell:AppsFolder\\{aumid}")),
        // 网址取 favicon 不在本里程碑，系统工具由 icon 模块单独处理
        Target::Url { .. } | Target::System { .. } => None,
    }
}

/// 图标提取统一使用的 SIIGBF 组合：只要图标、返回可以比请求更大。
/// SIIGBF 的 BitOr 不是 const，所以做成函数。
pub(crate) fn icon_flags() -> windows::Win32::UI::Shell::SIIGBF {
    windows::Win32::UI::Shell::SIIGBF_ICONONLY | windows::Win32::UI::Shell::SIIGBF_BIGGERSIZEOK
}

#[cfg(test)]
mod tests {
    use super::walk_lnk;
    use std::fs;
    use std::path::PathBuf;

    /// 在系统临时目录下建一个以进程号区分的子目录（同号重跑先清旧目录），测完由
    /// 各用例自己删除；断言失败残留的目录会在同进程下次重跑时被清掉。
    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("icondock-walk-lnk-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时目录不应失败");
        dir
    }

    fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
        paths.sort();
        paths
    }

    #[test]
    fn nested_lnk_files_are_collected() {
        let dir = temp_dir("nested");
        let sub = dir.join("子目录").join("更深层");
        fs::create_dir_all(&sub).unwrap();
        fs::write(dir.join("顶层.lnk"), b"").unwrap();
        fs::write(sub.join("深层.lnk"), b"").unwrap();
        let mut out = Vec::new();
        walk_lnk(&dir, &mut out);
        assert_eq!(
            sorted(out),
            sorted(vec![dir.join("顶层.lnk"), sub.join("深层.lnk")]),
            "嵌套子目录里的 .lnk 应当全部收集"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn uppercase_extension_is_collected() {
        let dir = temp_dir("upper");
        fs::write(dir.join("大写.LNK"), b"").unwrap();
        let mut out = Vec::new();
        walk_lnk(&dir, &mut out);
        assert_eq!(out, vec![dir.join("大写.LNK")], "大写 .LNK 也应当收集");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn non_lnk_files_are_skipped() {
        let dir = temp_dir("other");
        fs::write(dir.join("文档.ln2"), b"").unwrap();
        fs::write(dir.join("文本.txt"), b"").unwrap();
        fs::write(dir.join("无扩展名"), b"").unwrap();
        let mut out = Vec::new();
        walk_lnk(&dir, &mut out);
        assert!(out.is_empty(), "非 .lnk 文件不应当收集，实际收集到 {out:?}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
