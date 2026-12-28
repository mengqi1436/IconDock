//! 扫描应用库：开始菜单的用户级与系统级目录、用户桌面与公共桌面顶层的快捷方式，
//! 加 `shell:AppsFolder`。
//!
//! 全部写法来自 W3 探针（`docs/verification/spikes/w3-win32-data`）在本机的实测：
//! `SHGetKnownFolderPath(FOLDERID_AppsFolder)` 在本机会失败，取 AppsFolder 要用
//! 解析名 `shell:AppsFolder`，这个回退逻辑保留在这里。
//!
//! 桌面只收顶层的 `.lnk`，不递归：桌面文件夹里的东西不是桌面图标。桌面快捷方式
//! 与开始菜单快捷方式指向同一程序（解析出的目标路径忽略大小写）时只留开始菜单
//! 那份；解析失败或目标为空的条目保留。桌面没有扫出条目时不做任何目标解析。
//!
//! 扫描不做任何过滤，"卸载、帮助"等关键词的过滤由 `icondock-core::library` 负责。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IBindCtx, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
    BHID_SFObject, FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs,
    FOLDERID_PublicDesktop, IEnumIDList, IShellFolder, IShellItem, IShellLinkW,
    SHCreateItemFromParsingName, SHGetKnownFolderPath, ShellLink, StrRetToBufW, KF_FLAG_DEFAULT,
    SHCONTF_FOLDERS, SHCONTF_NONFOLDERS, SHGDN_FORPARSING, SHGDN_NORMAL,
};

use crate::com;
use crate::util::{pwstr_to_string, utf16_buf_to_string};
use icondock_core::model::Target;
use icondock_core::platform::{
    LibrarySource, PlatformError, PlatformResult, ScannedTarget, ShortcutInfo,
};

/// 扫描应用库。耗时有几百毫秒，调用方应放到后台线程。
pub(crate) fn scan_library() -> PlatformResult<Vec<ScannedTarget>> {
    com::with_com(|| {
        // 两个开始菜单目录都取不到时才算失败，单个失败跳过对应来源
        let user_dir = known_folder(&FOLDERID_Programs);
        let common_dir = known_folder(&FOLDERID_CommonPrograms);
        if user_dir.is_none() && common_dir.is_none() {
            return Err(PlatformError::System(
                "无法定位开始菜单目录（SHGetKnownFolderPath 失败）".to_owned(),
            ));
        }
        // 桌面两个目录（用户桌面与公共桌面）取不到就跳过，不算失败
        let desktop_user = known_folder(&FOLDERID_Desktop);
        let desktop_common = known_folder(&FOLDERID_PublicDesktop);
        let desktop_dirs = [desktop_user.as_deref(), desktop_common.as_deref()];

        // 解析快捷方式目标：已在初始化过 COM 的线程上，with_com 可重入
        let mut out = scan_dirs(
            user_dir.as_deref(),
            common_dir.as_deref(),
            &desktop_dirs,
            &mut |path| shortcut_target(path),
        );

        scan_apps_folder(&mut out)?;
        // 桌面快捷方式补上解析快照：真实目标绝对路径与自带参数、工作目录。
        // 删除桌面图标后仍能按快照回退启动；目标为空或解析失败的保持 None。
        fill_desktop_resolved(&mut out, &mut shortcut_info);
        Ok(out)
    })
}

/// 扫描主体：目录参数化，快捷方式目标经 `resolve` 闭包注入（不碰 COM，测试用临时
/// 目录驱动桌面分支）。
///
/// `user` / `common` 是开始菜单目录，递归收集；`desktops` 是用户桌面与公共桌面，
/// 各自传 `None` 表示取不到（跳过该目录），只收顶层 `.lnk`。桌面快捷方式若与开始
/// 菜单快捷方式指向同一程序（目标路径忽略大小写）不收录；解析失败或目标为空的
/// 条目保留。桌面一个条目都没有时 `resolve` 一次都不会被调用。
fn scan_dirs(
    user: Option<&Path>,
    common: Option<&Path>,
    desktops: &[Option<&Path>],
    resolve: &mut dyn FnMut(&Path) -> PlatformResult<Option<PathBuf>>,
) -> Vec<ScannedTarget> {
    let mut start_menu = Vec::new();
    if let Some(dir) = user {
        push_lnk_dir(dir, LibrarySource::UserStartMenu, &mut start_menu);
    }
    if let Some(dir) = common {
        push_lnk_dir(dir, LibrarySource::CommonStartMenu, &mut start_menu);
    }
    let mut desktop = Vec::new();
    for dir in desktops.iter().flatten() {
        push_lnk_top_level(dir, LibrarySource::Desktop, &mut desktop);
    }
    drop_desktop_duplicates(start_menu, desktop, resolve)
}

/// 快捷方式目标解析器。真实实现是 [`shortcut_target`]，测试用表驱动闭包替代，
/// 让去重逻辑不必碰 COM。
type ResolveTarget<'a> = &'a mut dyn FnMut(&Path) -> PlatformResult<Option<PathBuf>>;

/// 去重：桌面快捷方式若与已收录的开始菜单快捷方式指向同一个程序（解析出的目标
/// 路径，忽略大小写比较），丢弃桌面那份，开始菜单优先。解析失败或目标为空的条目
/// 保留——解析不出目标不构成重复的证据。
///
/// 桌面没有条目时原样返回开始菜单结果，`resolve` 一次都不调（开始菜单的快捷方式
/// 稍后还要为失效判定解析，这里不能让桌面为空的机器白解析一百多遍）；开始菜单没有
/// 条目时同理，桌面没有可冲突的对象，原样返回。本函数是纯函数，不碰 COM。
fn drop_desktop_duplicates(
    start_menu: Vec<ScannedTarget>,
    desktop: Vec<ScannedTarget>,
    resolve: ResolveTarget<'_>,
) -> Vec<ScannedTarget> {
    if desktop.is_empty() {
        return start_menu;
    }
    if start_menu.is_empty() {
        return desktop;
    }
    // 已收录条目的目标路径集合（小写）。解析失败的开始菜单条目不进集合。
    let known: HashSet<String> = start_menu
        .iter()
        .filter_map(|entry| match &entry.target {
            Target::Lnk { path, .. } => resolve(Path::new(path)).ok().flatten(),
            _ => None,
        })
        .map(|target| target.to_string_lossy().to_lowercase())
        .collect();
    start_menu
        .into_iter()
        .chain(desktop.into_iter().filter(|entry| match &entry.target {
            // 解析失败或目标为空：没有重复证据，保留
            Target::Lnk { path, .. } => match resolve(Path::new(path)) {
                Err(_) | Ok(None) => true,
                Ok(Some(target)) => !known.contains(&target.to_string_lossy().to_lowercase()),
            },
            _ => true,
        }))
        .collect()
}

/// 解析快捷方式的目标路径，环境变量已展开。返回 `Ok(None)` 表示目标为空（例如 MSI 广告快捷方式）。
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
            // 标志用默认值：shell 展开目标里的环境变量。Windows 自带程序的快捷方式
            // 目标写成 %windir%\system32\cmd.exe、%comspec%，拿原始写法（SLGP_RAWPATH）
            // 去判断存在性永远是不存在，一整批系统程序会被判成失效
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)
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

/// 解析快捷方式的完整启动信息：展开环境变量的目标绝对路径、自带参数与工作目录。
/// 目标为空返回 `Ok(None)`；目标不存在也返回 `Ok(None)`（不缓存失效路径）；
/// 目标本身是 `.lnk` 时递归解析到最终目标（深度上限 8，成环即停）。
pub(crate) fn shortcut_info(path: &Path) -> PlatformResult<Option<ShortcutInfo>> {
    let mut visited = HashSet::new();
    shortcut_info_inner(path, 0, &mut visited)
}

fn shortcut_info_inner(
    path: &Path,
    depth: usize,
    visited: &mut HashSet<String>,
) -> PlatformResult<Option<ShortcutInfo>> {
    if !path.exists() {
        return Err(PlatformError::NotFound(format!(
            "快捷方式不存在：{}",
            path.display()
        )));
    }
    if depth >= 8 {
        return Ok(None);
    }
    if !visited.insert(path.to_string_lossy().to_lowercase()) {
        return Ok(None);
    }
    let (target, args, working_dir) = com::with_com(|| {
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
            let mut buf = [0u16; 32768];
            // 标志用默认值：shell 展开目标里的环境变量（见 shortcut_target 的注释）
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)
                .map_err(|e| {
                    PlatformError::System(format!("无法解析快捷方式 {}：{e}", path.display()))
                })?;
            let target = utf16_buf_to_string(&buf);
            let mut args_buf = [0u16; 32768];
            let args = if link.GetArguments(&mut args_buf).is_ok() {
                utf16_buf_to_string(&args_buf)
            } else {
                String::new()
            };
            let mut dir_buf = [0u16; 32768];
            let working_dir = if link.GetWorkingDirectory(&mut dir_buf).is_ok() {
                utf16_buf_to_string(&dir_buf)
            } else {
                String::new()
            };
            Ok::<_, PlatformError>((target, args, working_dir))
        }
    })?;
    if target.is_empty() {
        return Ok(None);
    }
    let target_path = PathBuf::from(&target);
    let outer_args = if args.is_empty() { None } else { Some(args) };
    let outer_dir = if working_dir.is_empty() {
        None
    } else {
        Some(PathBuf::from(working_dir))
    };
    if target_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        && target_path.exists()
    {
        let inner = shortcut_info_inner(&target_path, depth + 1, visited)?;
        return Ok(inner.map(|mut info| {
            info.args = match (outer_args, info.args.take()) {
                (Some(a), Some(b)) => Some(format!("{a} {b}")),
                (Some(a), None) => Some(a),
                (None, b) => b,
            };
            if let Some(dir) = outer_dir {
                info.working_dir = Some(dir);
            }
            info
        }));
    }
    if !target_path.exists() {
        return Ok(None);
    }
    Ok(Some(ShortcutInfo {
        target: target_path,
        args: outer_args,
        working_dir: outer_dir,
    }))
}

/// 给扫描结果里的桌面快捷方式补解析快照；其余来源、已有快照或解析失败的保持原样。
fn fill_desktop_resolved(
    out: &mut [ScannedTarget],
    resolve: &mut dyn FnMut(&Path) -> PlatformResult<Option<ShortcutInfo>>,
) {
    for scanned in out.iter_mut() {
        if scanned.source != LibrarySource::Desktop {
            continue;
        }
        let Target::Lnk { path, resolved, .. } = &mut scanned.target else {
            continue;
        };
        if resolved.is_some() {
            continue;
        }
        if let Ok(Some(info)) = resolve(Path::new(path)) {
            *resolved = Some(info.into_resolved());
        }
    }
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
        push_scanned(path, source, out);
    }
}

/// 只收集目录顶层的 `.lnk`，不递归：桌面文件夹里的东西不是桌面图标。
fn push_lnk_top_level(dir: &Path, source: LibrarySource, out: &mut Vec<ScannedTarget>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        // 用 symlink_metadata 判断类型：目录与目录符号链接都不进入
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            push_scanned(path, source, out);
        }
    }
}

/// 把一个 `.lnk` 路径变成条目：显示名 = 文件名去掉 `.lnk` 扩展名。
fn push_scanned(path: PathBuf, source: LibrarySource, out: &mut Vec<ScannedTarget>) {
    let name = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    out.push(ScannedTarget {
        target: Target::Lnk {
            path: path.to_string_lossy().to_string(),
            display: Default::default(),
            resolved: None,
        },
        name,
        source,
    });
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
        Target::Lnk { path, resolved, .. } => {
            // 桌面快捷方式被删后，按保存的真实目标取图标，否则重启后图标会落空
            if !Path::new(path).exists() {
                if let Some(saved) = resolved {
                    if Path::new(&saved.path).exists() {
                        return Some(saved.path.clone());
                    }
                }
            }
            Some(path.clone())
        }
        Target::File { path, .. } | Target::Folder { path, .. } => Some(path.clone()),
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
    use super::{scan_dirs, walk_lnk};
    use icondock_core::model::{Display, Target};
    use icondock_core::platform::{LibrarySource, PlatformError, PlatformResult};
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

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

    /// 在目录下写一个空 `.lnk`（扫描只看扩展名，不读内容），返回它的路径。
    fn make_lnk(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"").expect("写空 .lnk 不应失败");
        path
    }

    /// 表驱动解析器：键是 `.lnk` 的完整路径字符串，值 `Some(目标)` / `None`（目标为空）；
    /// 表里没有的路径返回 [`PlatformError::NotFound`]。每次调用把 `calls` 加一。
    fn table_resolver(
        calls: &Rc<Cell<usize>>,
        table: Vec<(String, Option<String>)>,
    ) -> impl FnMut(&Path) -> PlatformResult<Option<PathBuf>> + '_ {
        let table: HashMap<String, Option<String>> = table.into_iter().collect();
        move |path: &Path| {
            calls.set(calls.get() + 1);
            match table.get(path.to_string_lossy().as_ref()) {
                Some(Some(target)) => Ok(Some(PathBuf::from(target))),
                Some(None) => Ok(None),
                None => Err(PlatformError::NotFound(format!(
                    "解析表里没有：{}",
                    path.display()
                ))),
            }
        }
    }

    /// 便捷构造解析表条目。
    fn row(lnk: &Path, target: Option<&str>) -> (String, Option<String>) {
        (
            lnk.to_string_lossy().to_string(),
            target.map(|t| t.to_owned()),
        )
    }

    /// 桌面独有快捷方式被收录：来源是 Desktop，显示名是文件名去掉扩展名。
    #[test]
    fn desktop_shortcut_is_scanned_with_desktop_source() {
        let menu = temp_dir("desktop-独有-菜单");
        let desktop = temp_dir("desktop-独有-桌面");
        let menu_lnk = make_lnk(&menu, "菜单应用.lnk");
        let desktop_lnk = make_lnk(&desktop, "桌面专属.lnk");
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(
            &calls,
            vec![
                row(&menu_lnk, Some("C:\\Apps\\菜单.exe")),
                row(&desktop_lnk, Some("C:\\Apps\\Unique.exe")),
            ],
        );
        let out = scan_dirs(Some(&menu), None, &[Some(&desktop), None], &mut resolve);
        let desktop_entries: Vec<_> = out
            .iter()
            .filter(|entry| entry.source == LibrarySource::Desktop)
            .collect();
        assert_eq!(desktop_entries.len(), 1, "桌面应有且只有一条：{out:?}");
        assert_eq!(desktop_entries[0].name, "桌面专属");
        assert_eq!(
            desktop_entries[0].target,
            Target::Lnk {
                path: desktop_lnk.to_string_lossy().to_string(),
                display: Display::default(),
                resolved: None,
            },
            "桌面条目的目标应当指向桌面的 .lnk 本身"
        );
        for dir in [&menu, &desktop] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// 桌面快捷方式与开始菜单某个快捷方式文件不同、名字也不同、但指向同一个
    /// exe 时不重复收录，只留开始菜单那条。
    #[test]
    fn desktop_shortcut_with_same_program_is_dropped() {
        let menu = temp_dir("desktop-同程序-菜单");
        let desktop = temp_dir("desktop-同程序-桌面");
        let menu_lnk = make_lnk(&menu, "正式名.lnk");
        let desktop_lnk = make_lnk(&desktop, "另一个名字.lnk");
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(
            &calls,
            vec![
                row(&menu_lnk, Some("C:\\Apps\\X.exe")),
                row(&desktop_lnk, Some("C:\\Apps\\X.exe")),
            ],
        );
        let out = scan_dirs(Some(&menu), None, &[Some(&desktop), None], &mut resolve);
        assert_eq!(out.len(), 1, "同一程序只应留开始菜单那条：{out:?}");
        assert_eq!(out[0].source, LibrarySource::UserStartMenu);
        assert_eq!(out[0].name, "正式名");
        for dir in [&menu, &desktop] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// 桌面只扫顶层：子文件夹里的 .lnk 不是桌面图标，不收。
    #[test]
    fn lnk_inside_desktop_subfolder_is_not_collected() {
        let desktop = temp_dir("desktop-子目录");
        let sub = desktop.join("子文件夹");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("深层.lnk"), b"").unwrap();
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(&calls, vec![]);
        let out = scan_dirs(None, None, &[Some(&desktop), None], &mut resolve);
        assert!(out.is_empty(), "桌面子文件夹的 .lnk 不该收录：{out:?}");
        fs::remove_dir_all(&desktop).unwrap();
    }

    /// 桌面目录不存在（取不到 known folder 传 None，或路径本身不存在）时，
    /// 结果与没有桌面来源时完全一致。
    #[test]
    fn missing_desktop_directory_changes_nothing() {
        let menu = temp_dir("desktop-目录不存在-菜单");
        let menu_lnk = make_lnk(&menu, "应用.lnk");
        let absent = temp_dir("desktop-目录不存在-空桌面");
        fs::remove_dir_all(&absent).unwrap();
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(&calls, vec![row(&menu_lnk, Some("C:\\Apps\\M.exe"))]);
        let baseline = scan_dirs(Some(&menu), None, &[None, None], &mut resolve);
        let with_absent = scan_dirs(Some(&menu), None, &[Some(&absent), None], &mut resolve);
        assert_eq!(baseline, with_absent, "不存在的桌面目录不该改变结果");
        assert_eq!(baseline.len(), 1, "基准应当只有开始菜单那一条");
        assert_eq!(baseline[0].source, LibrarySource::UserStartMenu);
        fs::remove_dir_all(&menu).unwrap();
    }

    /// 桌面为空（目录存在但一个 .lnk 都没有）时，解析闭包一次都不被调用：
    /// 开始菜单的条目不为去重白白解析。
    #[test]
    fn empty_desktop_never_resolves_targets() {
        let menu = temp_dir("desktop-空桌面-菜单");
        let menu_lnk = make_lnk(&menu, "应用.lnk");
        let desktop = temp_dir("desktop-空桌面-桌面");
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(&calls, vec![row(&menu_lnk, Some("C:\\Apps\\M.exe"))]);
        let out = scan_dirs(Some(&menu), None, &[Some(&desktop), None], &mut resolve);
        assert_eq!(out.len(), 1, "结果应当只有开始菜单那条：{out:?}");
        assert_eq!(calls.get(), 0, "桌面为空时不应解析任何快捷方式");
        for dir in [&menu, &desktop] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// 桌面快捷方式解析失败（表里没有）或目标为空（Ok(None)）时都保留。
    #[test]
    fn desktop_shortcut_with_unresolvable_target_is_kept() {
        let menu = temp_dir("desktop-解析不出-菜单");
        let desktop = temp_dir("desktop-解析不出-桌面");
        let menu_lnk = make_lnk(&menu, "菜单.lnk");
        let broken = make_lnk(&desktop, "解析失败.lnk");
        let empty = make_lnk(&desktop, "目标为空.lnk");
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(
            &calls,
            vec![
                row(&menu_lnk, Some("C:\\Apps\\M.exe")),
                // broken 故意不进表：解析返回 Err
                row(&empty, None),
            ],
        );
        let out = scan_dirs(Some(&menu), None, &[Some(&desktop), None], &mut resolve);
        assert_eq!(out.len(), 3, "两条解析不出的桌面条目都要保留：{out:?}");
        let desktop_entries: Vec<_> = out
            .iter()
            .filter(|entry| entry.source == LibrarySource::Desktop)
            .collect();
        assert_eq!(desktop_entries.len(), 2, "两条桌面条目都该在：{out:?}");
        let names: Vec<&str> = desktop_entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(
            names.contains(&"解析失败"),
            "解析失败的条目要保留：{names:?}"
        );
        assert!(
            names.contains(&"目标为空"),
            "目标为空的条目要保留：{names:?}"
        );
        // 文件名去扩展名的断言顺带覆盖：解析失败的那条路径不进表，只看得到文件名
        assert!(broken.file_name().is_some());
        for dir in [&menu, &desktop] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// 重复判定忽略目标路径的大小写：`C:\Apps\X.exe` 与 `c:\apps\x.exe` 视为同一程序。
    #[test]
    fn duplicate_check_ignores_target_case() {
        let menu = temp_dir("desktop-大小写-菜单");
        let desktop = temp_dir("desktop-大小写-桌面");
        let menu_lnk = make_lnk(&menu, "菜单.lnk");
        let desktop_lnk = make_lnk(&desktop, "桌面.lnk");
        let calls = Rc::new(Cell::new(0usize));
        let mut resolve = table_resolver(
            &calls,
            vec![
                row(&menu_lnk, Some("C:\\Apps\\X.exe")),
                row(&desktop_lnk, Some("c:\\apps\\x.exe")),
            ],
        );
        let out = scan_dirs(Some(&menu), None, &[Some(&desktop), None], &mut resolve);
        assert_eq!(out.len(), 1, "目标路径只差大小写也算同一程序：{out:?}");
        assert_eq!(out[0].source, LibrarySource::UserStartMenu);
        for dir in [&menu, &desktop] {
            fs::remove_dir_all(dir).unwrap();
        }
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

    /// 用 shell 在目录下写一个真实的 `.lnk`，目标由 [`IShellLinkW::SetPath`] 原样给定
    /// （含 `%变量%` 的写法会原样存进去）。返回它的路径，由调用方删除。
    fn make_real_lnk(dir: &Path, name: &str, target: &str) -> PathBuf {
        use super::{CoCreateInstance, IPersistFile, IShellLinkW, ShellLink, CLSCTX_INPROC_SERVER};
        use windows::core::{Interface, HSTRING};

        let path = dir.join(name);
        crate::com::with_com(|| unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .expect("创建快捷方式对象不应失败");
            link.SetPath(&HSTRING::from(target))
                .expect("设置快捷方式目标不应失败");
            let persist: IPersistFile = link.cast().expect("获取文件接口不应失败");
            persist
                .Save(&HSTRING::from(path.as_os_str()), true)
                .expect("保存快捷方式不应失败");
        });
        path
    }

    /// 目标写成环境变量的快捷方式（Windows 自带的命令提示符、PowerShell、管理工具
    /// 都是这样），解析结果要给展开后的路径：失效判定拿它判断目标存不存在，
    /// 带着变量名的原始写法永远判成"不存在"，一整批系统程序会被当成失效藏起来。
    #[test]
    fn shortcut_target_expands_environment_variables() {
        use super::{
            shortcut_target, CoCreateInstance, IPersistFile, IShellLinkW, ShellLink,
            CLSCTX_INPROC_SERVER, STGM_READ,
        };
        use crate::util::utf16_buf_to_string;
        use windows::core::{Interface, HSTRING};
        use windows::Win32::UI::Shell::SLGP_RAWPATH;

        let dir = temp_dir("shortcut-env");
        let comspec = std::env::var("ComSpec").expect("ComSpec 应当存在");
        let lnk = make_real_lnk(&dir, "命令提示符.lnk", "%ComSpec%");
        // 前提：shell 把变量写法原样存下了。哪天它改成保存时就展开，这条测试就测不到
        // 展开，要换一种造法
        let stored = crate::com::with_com(|| unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .expect("创建快捷方式对象不应失败");
            let persist: IPersistFile = link.cast().expect("获取文件接口不应失败");
            persist
                .Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)
                .expect("读回快捷方式不应失败");
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .expect("读回原始目标不应失败");
            utf16_buf_to_string(&buf)
        });
        assert_eq!(stored, "%ComSpec%", "前提变了：shell 没有原样保存变量写法");

        let target = shortcut_target(&lnk).expect("解析快捷方式不应失败");
        // 路径不区分大小写：shell 读回时按磁盘上的实际大小写，环境变量值未必一致
        let lowered = target
            .as_deref()
            .map(|t| t.to_string_lossy().to_lowercase());
        assert_eq!(
            lowered,
            Some(comspec.to_lowercase()),
            "目标要按展开环境变量后的路径给出"
        );
        assert!(
            target.expect("应当是 Some").exists(),
            "展开后的目标应当存在"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 目标是普通路径的快捷方式，解析结果原样给出。
    #[test]
    fn shortcut_target_keeps_plain_path() {
        use super::shortcut_target;

        let dir = temp_dir("shortcut-plain");
        let notepad = format!(
            r"{}\System32\notepad.exe",
            std::env::var("SystemRoot").expect("SystemRoot 应当存在")
        );
        let lnk = make_real_lnk(&dir, "记事本.lnk", &notepad);
        assert!(Path::new(&notepad).exists(), "前提：记事本应当存在");
        let target = shortcut_target(&lnk).expect("解析快捷方式不应失败");
        assert_eq!(target, Some(PathBuf::from(&notepad)));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 目标不存在的快捷方式仍然给 `Some(展开后的路径)`，不是 `None`：调用方靠
    /// `None` 识别"目标为空"（广告快捷方式），靠路径存在性识别失效，两者不能混。
    #[test]
    fn shortcut_target_reports_missing_target_as_expanded_path() {
        use super::shortcut_target;

        let dir = temp_dir("shortcut-missing");
        let lnk = make_real_lnk(&dir, "已卸载.lnk", r"%TEMP%\icondock-test-nope.exe");
        let expected = std::env::temp_dir().join("icondock-test-nope.exe");
        let target = shortcut_target(&lnk).expect("解析快捷方式不应失败");
        assert_eq!(target, Some(expected), "缺失的目标也要给展开后的路径");
        assert!(!target.expect("应当是 Some").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 造一个带参数与工作目录的真实 .lnk。
    fn make_real_lnk_with(
        dir: &Path,
        name: &str,
        target: &str,
        args: Option<&str>,
        working_dir: Option<&str>,
    ) -> PathBuf {
        use super::{CoCreateInstance, IPersistFile, IShellLinkW, ShellLink, CLSCTX_INPROC_SERVER};
        use windows::core::{Interface, HSTRING};

        let path = dir.join(name);
        crate::com::with_com(|| unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .expect("创建快捷方式对象不应失败");
            link.SetPath(&HSTRING::from(target))
                .expect("设置快捷方式目标不应失败");
            if let Some(args) = args {
                link.SetArguments(&HSTRING::from(args))
                    .expect("设置快捷方式参数不应失败");
            }
            if let Some(work) = working_dir {
                link.SetWorkingDirectory(&HSTRING::from(work))
                    .expect("设置快捷方式工作目录不应失败");
            }
            let persist: IPersistFile = link.cast().expect("获取文件接口不应失败");
            persist
                .Save(&HSTRING::from(path.as_os_str()), true)
                .expect("保存快捷方式不应失败");
        });
        path
    }

    #[test]
    fn shortcut_info_reads_target_arguments_and_working_directory() {
        use super::shortcut_info;

        let dir = temp_dir("info-full");
        let comspec = std::env::var("ComSpec").expect("ComSpec 应当存在");
        let work = dir.to_string_lossy().to_string();
        let lnk = make_real_lnk_with(
            &dir,
            "命令提示符.lnk",
            &comspec,
            Some("/c echo hi"),
            Some(&work),
        );
        let info = shortcut_info(&lnk)
            .expect("解析快捷方式不应失败")
            .expect("应当有解析结果");
        assert_eq!(
            info.target.to_string_lossy().to_lowercase(),
            comspec.to_lowercase(),
            "目标要按展开环境变量后的绝对路径给出"
        );
        assert_eq!(info.args.as_deref(), Some("/c echo hi"));
        assert_eq!(info.working_dir, Some(dir.clone()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shortcut_info_follows_chained_shortcut_to_final_target() {
        use super::shortcut_info;

        let dir = temp_dir("info-chain");
        let comspec = std::env::var("ComSpec").expect("ComSpec 应当存在");
        let work = dir.to_string_lossy().to_string();
        let inner = make_real_lnk_with(&dir, "内层.lnk", &comspec, Some("/c inner"), Some(&work));
        let outer = make_real_lnk_with(
            &dir,
            "外层.lnk",
            &inner.to_string_lossy(),
            Some("/c outer"),
            None,
        );
        let info = shortcut_info(&outer)
            .expect("解析快捷方式不应失败")
            .expect("链式快捷方式应当解析到最终目标");
        assert_eq!(
            info.target.to_string_lossy().to_lowercase(),
            comspec.to_lowercase(),
            "要拿到最终目标而不是内层 .lnk"
        );
        // 实测 shell 保存指向 .lnk 的快捷方式时已把目标展开到最终 exe，参数取内层的
        assert_eq!(info.args.as_deref(), Some("/c inner"));
        assert_eq!(
            info.working_dir,
            Some(dir.clone()),
            "外层没有工作目录时用内层的"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shortcut_info_returns_none_for_empty_or_missing_target() {
        use super::{
            shortcut_info, CoCreateInstance, IPersistFile, IShellLinkW, ShellLink,
            CLSCTX_INPROC_SERVER,
        };
        use windows::core::{Interface, HSTRING};

        let dir = temp_dir("info-empty");
        let empty = dir.join("空目标.lnk");
        crate::com::with_com(|| unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            persist
                .Save(&HSTRING::from(empty.as_os_str()), true)
                .unwrap();
        });
        assert_eq!(
            shortcut_info(&empty).expect("解析空目标不应报错"),
            None,
            "目标为空（MSI 广告快捷方式）时没有绝对路径可保存"
        );

        let missing = make_real_lnk(&dir, "缺失目标.lnk", r"%TEMP%\icondock-test-nope-2.exe");
        assert_eq!(
            shortcut_info(&missing).expect("解析缺失目标不应报错"),
            None,
            "目标不存在时不保存快照"
        );

        let absent = dir.join("不存在.lnk");
        assert!(matches!(
            shortcut_info(&absent),
            Err(PlatformError::NotFound(_))
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fill_desktop_resolved_only_fills_desktop_entries() {
        use super::fill_desktop_resolved;
        use icondock_core::platform::{ScannedTarget, ShortcutInfo};

        let desktop = ScannedTarget {
            target: Target::Lnk {
                path: r"C:\Users\a\Desktop\微信.lnk".to_owned(),
                display: Display::default(),
                resolved: None,
            },
            name: "微信".to_owned(),
            source: LibrarySource::Desktop,
        };
        let menu = ScannedTarget {
            target: Target::Lnk {
                path: r"C:\ProgramData\Microsoft\Windows\Start Menu\微信.lnk".to_owned(),
                display: Display::default(),
                resolved: None,
            },
            name: "微信".to_owned(),
            source: LibrarySource::UserStartMenu,
        };
        let mut out = vec![desktop, menu];
        let mut calls = 0usize;
        let mut resolve = |path: &Path| -> PlatformResult<Option<ShortcutInfo>> {
            calls += 1;
            assert_eq!(path, Path::new(r"C:\Users\a\Desktop\微信.lnk"));
            Ok(Some(ShortcutInfo {
                target: PathBuf::from(r"C:\Program Files\WeChat\WeChat.exe"),
                args: Some("--demo".to_owned()),
                working_dir: Some(PathBuf::from(r"C:\Program Files\WeChat")),
            }))
        };
        fill_desktop_resolved(&mut out, &mut resolve);
        assert_eq!(calls, 1, "只解析桌面条目");
        match &out[0].target {
            Target::Lnk {
                resolved: Some(saved),
                ..
            } => {
                assert_eq!(saved.path, r"C:\Program Files\WeChat\WeChat.exe");
                assert_eq!(saved.args.as_deref(), Some("--demo"));
                assert_eq!(
                    saved.working_dir.as_deref(),
                    Some(r"C:\Program Files\WeChat")
                );
            }
            other => panic!("桌面条目应当补上解析快照：{other:?}"),
        }
        match &out[1].target {
            Target::Lnk { resolved, .. } => assert!(resolved.is_none(), "开始菜单条目不在补全范围"),
            other => panic!("应当是快捷方式：{other:?}"),
        }
    }

    #[test]
    fn shell_item_path_falls_back_to_saved_target_when_lnk_missing() {
        use super::shell_item_path;
        use icondock_core::model::ResolvedShortcut;

        let dir = temp_dir("shell-item");
        let app = dir.join("app.exe");
        fs::write(&app, b"").unwrap();
        let dead = dir.join("桌面图标.lnk");
        let saved = ResolvedShortcut {
            path: app.to_string_lossy().into_owned(),
            args: None,
            working_dir: None,
        };
        let missing_lnk = Target::Lnk {
            path: dead.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved.clone()),
        };
        assert_eq!(
            shell_item_path(&missing_lnk),
            Some(app.to_string_lossy().into_owned()),
            "快捷方式被删后按保存的目标取图"
        );

        let live_lnk = dir.join("live.lnk");
        fs::write(&live_lnk, b"").unwrap();
        let live = Target::Lnk {
            path: live_lnk.to_string_lossy().into_owned(),
            display: Display::default(),
            resolved: Some(saved),
        };
        assert_eq!(
            shell_item_path(&live),
            Some(live_lnk.to_string_lossy().into_owned()),
            "快捷方式还在时仍用快捷方式本身"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
