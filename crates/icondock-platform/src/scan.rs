//! 扫描应用库：用户/系统开始菜单（递归）、用户/公共桌面（只收顶层 `.lnk`）、以及 `shell:AppsFolder`。
//!
//! 注意取 AppsFolder 要用解析名 `shell:AppsFolder`，`SHGetKnownFolderPath(FOLDERID_AppsFolder)` 会失败。
//! 桌面快捷方式与开始菜单指向同一程序时只留开始菜单那份；解析不出目标的保留。
//! 扫描本身不过滤"卸载、帮助"等关键词，过滤在 `icondock-core::library` 做。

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
        // 两个开始菜单目录都拿不到才算失败，只丢一个时跳过那部分
        let user_dir = known_folder(&FOLDERID_Programs);
        let common_dir = known_folder(&FOLDERID_CommonPrograms);
        if user_dir.is_none() && common_dir.is_none() {
            return Err(PlatformError::System(
                "无法定位开始菜单目录（SHGetKnownFolderPath 失败）".to_owned(),
            ));
        }
        let desktop_user = known_folder(&FOLDERID_Desktop);
        let desktop_common = known_folder(&FOLDERID_PublicDesktop);
        let desktop_dirs = [desktop_user.as_deref(), desktop_common.as_deref()];

        let mut out = scan_dirs(
            user_dir.as_deref(),
            common_dir.as_deref(),
            &desktop_dirs,
            &mut |path| shortcut_target(path),
        );

        scan_apps_folder(&mut out)?;
        // 给桌面条目记下真实目标快照：以后桌面图标被删了，还能按快照回退启动
        fill_desktop_resolved(&mut out, &mut shortcut_info);
        Ok(out)
    })
}

/// 扫描目录并去重。目录与解析函数都作为参数传入，测试可以不用 COM、直接用临时目录驱动。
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

type ResolveTarget<'a> = &'a mut dyn FnMut(&Path) -> PlatformResult<Option<PathBuf>>;

/// 桌面快捷方式若与开始菜单快捷方式指向同一程序（目标路径忽略大小写），丢掉桌面那份。
/// 解析失败或目标为空的保留：解析不出来不算重复的证据。任一方为空时直接返回，不调用 `resolve`，
/// 免得桌面为空的机器白白解析一百多个开始菜单快捷方式。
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
            // GetPath 必须用默认标志让系统展开环境变量：自带程序的快捷方式写的是
            // %windir%\system32\cmd.exe、%comspec%，如果用 SLGP_RAWPATH 拿原始字符串去判断
            // 文件存在，系统自带工具会整批被误判失效并隐藏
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

/// 解析快捷方式的目标路径（已展开环境变量）、参数和工作目录。
/// 目标为空或目标文件不存在时返回 `Ok(None)`（不缓存失效路径）；目标是另一个 `.lnk` 时继续往里追，最多 8 层防死循环。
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
            // 同 shortcut_target：默认标志才会展开环境变量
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

fn known_folder(guid: &windows::core::GUID) -> Option<PathBuf> {
    // 系统返回的字符串用 CoTaskMemFree 释放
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
        // 不跟随符号链接，防止目录链接绕成环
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

fn walk_lnk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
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
    unsafe {
        // 不用 SHGetKnownFolderPath(FOLDERID_AppsFolder)：实测会失败，解析名 shell:AppsFolder 才稳
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None::<&IBindCtx>)
                .map_err(|e| {
                    PlatformError::System(format!("无法打开应用列表（AppsFolder）：{e}"))
                })?;
        let folder: IShellFolder = item
            .BindToHandler::<_, IShellFolder>(None::<&IBindCtx>, &BHID_SFObject)
            .map_err(|e| PlatformError::System(format!("无法绑定应用列表：{e}")))?;

        let mut enum_obj: Option<IEnumIDList> = None;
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
            if enumerator.Next(&mut pidls, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            for &pidl in &pidls[..fetched as usize] {
                if let Some(scanned) = read_appx_entry(&folder, pidl, &mut display_buf) {
                    out.push(scanned);
                }
                // pidl 是系统分配的内存，每条用完都要释放
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
            }
            if (fetched as usize) < pidls.len() {
                break;
            }
        }
        Ok(())
    }
}

unsafe fn read_appx_entry(
    folder: &IShellFolder,
    pidl: *mut ITEMIDLIST,
    display_buf: &mut [u16; 2048],
) -> Option<ScannedTarget> {
    let name = display_name(folder, pidl, SHGDN_NORMAL, display_buf)?;
    let parsing = display_name(folder, pidl, SHGDN_FORPARSING, display_buf)?;
    // 解析名是 包族名!应用ID；不带 `!` 的是控制面板页之类的系统项，不是打包应用，跳过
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

/// 取图标用的 shell 路径：商店应用挂 `shell:AppsFolder\` 前缀；网址和系统工具不走这里。
pub(crate) fn shell_item_path(target: &Target) -> Option<String> {
    match target {
        Target::Lnk { path, resolved, .. } => {
            // 桌面快捷方式被删了就按快照里的真实目标取图标，免得重启后图标没了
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
        Target::Url { .. } | Target::System { .. } => None,
    }
}

/// 只要图标，且允许返回比请求尺寸大的位图。SIIGBF 的位或运算不是 const，只能写成函数。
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

    /// 测试结束（含 panic）自动清理临时目录。
    struct TempDirGuard(PathBuf);
    impl std::ops::Deref for TempDirGuard {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }
    impl AsRef<Path> for TempDirGuard {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDirGuard {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "icondock-walk-lnk-{tag}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("建临时目录不应失败");
        TempDirGuard(dir)
    }

    fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
        paths.sort();
        paths
    }

    /// 扫描只看扩展名不读内容，所以空文件就够当 `.lnk` 用。
    fn make_lnk(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"").expect("写空 .lnk 不应失败");
        path
    }

    /// 假的快捷方式解析器：按表查结果，表里没有就报错，并用 `calls` 记录被调了几次。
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

    fn row(lnk: &Path, target: Option<&str>) -> (String, Option<String>) {
        (
            lnk.to_string_lossy().to_string(),
            target.map(|t| t.to_owned()),
        )
    }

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
    }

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
    }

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
    }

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
    }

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
    }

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
            vec![row(&menu_lnk, Some("C:\\Apps\\M.exe")), row(&empty, None)],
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
        assert!(broken.file_name().is_some());
    }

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
    }

    #[test]
    fn uppercase_extension_is_collected() {
        let dir = temp_dir("upper");
        fs::write(dir.join("大写.LNK"), b"").unwrap();
        let mut out = Vec::new();
        walk_lnk(&dir, &mut out);
        assert_eq!(out, vec![dir.join("大写.LNK")], "大写 .LNK 也应当收集");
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
    }

    /// 通过系统 COM 创建真实的 `.lnk`（`SetPath` 会把 `%变量%` 原样写进去）。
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

    /// 锁住 `GetPath` 展开环境变量的行为：Windows 自带工具写的是 `%ComSpec%` 这类变量路径，
    /// 不展开会被误判成目标不存在而隐藏。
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
        // 先确认 shell 存文件时确实原样保留了 `%ComSpec%`；若哪天系统改成保存时就展开，这里要换造法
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
        // 比较忽略大小写：shell 按磁盘实际大小写返回，环境变量值的大小写未必一致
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
    }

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
    }

    /// 目标文件不存在时也要返回展开后的路径（`Some`）：`None` 只留给"目标为空"的广告快捷方式，
    /// 两者含义不同不能混。
    #[test]
    fn shortcut_target_reports_missing_target_as_expanded_path() {
        use super::shortcut_target;

        let dir = temp_dir("shortcut-missing");
        let lnk = make_real_lnk(&dir, "已卸载.lnk", r"%TEMP%\icondock-test-nope.exe");
        let expected = std::env::temp_dir().join("icondock-test-nope.exe");
        let target = shortcut_target(&lnk).expect("解析快捷方式不应失败");
        assert_eq!(target, Some(expected), "缺失的目标也要给展开后的路径");
        assert!(!target.expect("应当是 Some").exists());
    }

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
        assert_eq!(info.working_dir, Some((*dir).clone()));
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
        // shell 保存指向 .lnk 的快捷方式时会直接把目标写成最终 exe，所以这里参数取的是内层那份
        assert_eq!(info.args.as_deref(), Some("/c inner"));
        assert_eq!(
            info.working_dir,
            Some((*dir).clone()),
            "外层没有工作目录时用内层的"
        );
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
    }
}
