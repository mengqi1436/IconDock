// A4 探针 4：系统工具可解析性（DESIGN.md 4.6）+ 电源 API 只读查询 + 应用库去重统计（选做 5+6）
// SHCreateItemFromParsingName 仅解析不启动；绝不调用任何改变系统状态的函数。只输出计数。
#![allow(non_snake_case)]
use core::ffi::c_void;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, Interface, PWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, IPersistFile,
    IBindCtx, STGM_READ,
};
use windows::Win32::System::Power::{IsPwrHibernateAllowed, IsPwrSuspendAllowed};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Programs, BHID_SFObject, IEnumIDList, IShellFolder, IShellItem, IShellLinkW,
    KF_FLAG_DEFAULT, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS, SHCreateItemFromParsingName, SHGDN_FORPARSING,
    SHGetKnownFolderPath, SLGP_RAWPATH, ShellLink, StrRetToBufW,
};

// ---------- 开始菜单 .lnk 枚举与解析（复制自 W3 探针，只保留 target） ----------
fn walk_lnk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if md.is_dir() {
            walk_lnk(&p, out);
        } else if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
            out.push(p);
        }
    }
}

fn parse_lnk(path: &Path) -> Option<String> {
    unsafe {
        let link = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf = link.cast::<IPersistFile>().ok()?;
        let wide = HSTRING::from(path.as_os_str().to_string_lossy().as_ref());
        pf.Load(&wide, STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn known_folder(guid: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        match SHGetKnownFolderPath(guid, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let s = if p.as_ptr().is_null() { String::new() } else { p.to_string().unwrap_or_default() };
                CoTaskMemFree(Some(p.as_ptr() as *const c_void));
                if s.is_empty() { None } else { Some(PathBuf::from(s)) }
            }
            Err(_) => None,
        }
    }
}

// ---------- AppsFolder 枚举（复制自 W3 探针第 2 项，只取解析名） ----------
fn enum_apps_folder() -> Result<(usize, usize, Vec<String>), String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None::<&IBindCtx>)
            .map_err(|e| format!("解析 shell:AppsFolder 失败: {}", e))?;
        let folder: IShellFolder = item.BindToHandler::<_, IShellFolder>(None::<&IBindCtx>, &BHID_SFObject)
            .map_err(|e| format!("BindToHandler 失败: {}", e))?;
        let mut enum_obj: Option<IEnumIDList> = None;
        folder.EnumObjects(
            Default::default(),
            (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32,
            &mut enum_obj,
        ).ok().map_err(|e| format!("EnumObjects 失败: {}", e))?;
        let enumerator = enum_obj.ok_or("无枚举器")?;

        let mut total = 0usize;
        let mut unpacked = 0usize;
        let mut parsing_names = vec![];
        let mut buf = [0u16; 2048];
        loop {
            let mut pidls: [*mut ITEMIDLIST; 64] = std::mem::zeroed();
            let mut fetched: u32 = 0;
            let hr = enumerator.Next(&mut pidls, Some(&mut fetched));
            if hr.is_err() || fetched == 0 { break; }
            for &pidl in &pidls[..fetched as usize] {
                total += 1;
                let mut strret: STRRET = std::mem::zeroed();
                if folder.GetDisplayNameOf(pidl, SHGDN_FORPARSING, &mut strret).is_ok()
                    && StrRetToBufW(&mut strret, None, &mut buf).is_ok()
                {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    let parsing = String::from_utf16_lossy(&buf[..end]);
                    if !parsing.contains('!') {
                        unpacked += 1;
                        parsing_names.push(parsing);
                    }
                }
                CoTaskMemFree(Some(pidl as *const c_void));
            }
            if fetched < 64 { break; }
        }
        Ok((total, unpacked, parsing_names))
    }
}

fn main() {
    println!("=== A4 探针 4：系统工具可解析性 + 电源 API + 应用库去重 ===");
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    // ---------- [5] 4.6 表中的 CLSID 可解析性（仅解析，不启动） ----------
    println!("\n[5] 4.6 系统工具 CLSID 解析（SHCreateItemFromParsingName，等价 SHParseDisplayName）:");
    let clsids: Vec<(&str, &str)> = vec![
        ("此电脑(DESIGN)", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
        ("回收站(DESIGN)", "shell:::{645FF040-5081-101B-9F08-00AA002F954E}"),
        ("运行(DESIGN)", "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
        ("显示桌面(DESIGN)", "shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}"),
        ("显示桌面(W3报告值,对照)", "shell:::{3080F90D-D7AD-11D9-BD98-0000947B0257}"),
        ("ms-settings:(DESIGN)", "ms-settings:"),
    ];
    for (label, s) in &clsids {
        let r: Result<IShellItem, _> =
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(*s), None::<&IBindCtx>) };
        match r {
            Ok(_) => println!("  {} -> 可解析  ({})", label, s),
            Err(e) => println!("  {} -> 解析失败 {:#x} ({})", label, e.code().0 as u32, s),
        }
    }

    println!("\n[5] 电源权限只读查询:");
    unsafe {
        println!("  IsPwrSuspendAllowed()  = {}", IsPwrSuspendAllowed() != 0);
        println!("  IsPwrHibernateAllowed() = {}", IsPwrHibernateAllowed() != 0);
    }

    // ---------- [6] 应用库去重统计（只输出计数） ----------
    println!("\n[6] 应用库去重统计:");
    let user_dir = known_folder(&FOLDERID_Programs);
    let common_dir = known_folder(&FOLDERID_CommonPrograms);
    let mut lnks: Vec<(PathBuf, bool)> = vec![]; // (路径, 是否系统级)
    if let Some(d) = &user_dir {
        let mut v = vec![]; walk_lnk(d, &mut v);
        lnks.extend(v.into_iter().map(|p| (p, false)));
    }
    if let Some(d) = &common_dir {
        let mut v = vec![]; walk_lnk(d, &mut v);
        lnks.extend(v.into_iter().map(|p| (p, true)));
    }
    println!("  开始菜单 .lnk 总数: {}（用户级 {} + 系统级 {}）",
        lnks.len(),
        lnks.iter().filter(|(_, s)| !s).count(),
        lnks.iter().filter(|(_, s)| *s).count());

    // 1) 文件名相同的 .lnk
    let mut by_name: HashMap<String, Vec<bool>> = HashMap::new();
    for (p, is_common) in &lnks {
        let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        by_name.entry(name).or_default().push(*is_common);
    }
    let dup_groups: Vec<(&String, &Vec<bool>)> = by_name.iter().filter(|(_, v)| v.len() >= 2).collect();
    let dup_lnk_total: usize = dup_groups.iter().map(|(_, v)| v.len()).sum();
    let cross_root: usize = dup_groups.iter().filter(|(_, v)| v.iter().any(|s| !*s) && v.iter().any(|s| *s)).count();
    println!("  文件名相同的 .lnk：组数 {}，涉及 .lnk {} 个；其中跨用户级/系统级同名组 {} 个", dup_groups.len(), dup_lnk_total, cross_root);

    // 2) 指向同一目标文件的 .lnk
    let mut by_target: HashMap<String, usize> = HashMap::new();
    let mut parse_fail = 0usize;
    let mut empty_target = 0usize;
    for (p, _) in &lnks {
        match parse_lnk(p) {
            None => parse_fail += 1,
            Some(t) => {
                if t.is_empty() { empty_target += 1; }
                else { *by_target.entry(t.to_lowercase()).or_default() += 1; }
            }
        }
    }
    let same_target_groups = by_target.values().filter(|c| **c >= 2).count();
    let same_target_lnks: usize = by_target.values().filter(|c| **c >= 2).sum();
    println!("  指向同一目标文件的 .lnk：组数 {}，涉及 .lnk {} 个（解析失败 {}，空目标 {}）",
        same_target_groups, same_target_lnks, parse_fail, empty_target);

    // 3) AppsFolder 非打包条目与开始菜单 .lnk 重合
    match enum_apps_folder() {
        Ok((total, unpacked, parsings)) => {
            let lnk_paths: std::collections::HashSet<String> =
                lnks.iter().map(|(p, _)| p.to_string_lossy().to_lowercase()).collect();
            let overlap = parsings.iter().filter(|s| lnk_paths.contains(&s.to_lowercase())).count();
            let lnk_like = parsings.iter().filter(|s| s.to_lowercase().ends_with(".lnk")).count();
            println!("  AppsFolder 总条目 {}，非打包（解析名不含 !）{} 条；其中解析名以 .lnk 结尾的 {} 条，与开始菜单 .lnk 路径完全重合 {} 条",
                total, unpacked, lnk_like, overlap);
        }
        Err(e) => println!("  AppsFolder 枚举失败: {}", e),
    }

    println!("\n=== 探针 4 结束（未启动任何程序，未改变任何系统状态） ===");
}
