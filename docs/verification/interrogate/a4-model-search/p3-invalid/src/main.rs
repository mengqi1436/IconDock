// A4 探针 3：失效判定规则（DESIGN.md 6.3）+ 过滤规则计数
// 只输出计数与系统自带（目标位于 C:\Windows\）条目的名称，绝不输出用户第三方条目的名称/路径。
// 无窗口、无 UAC、不写注册表、不启动任何程序。
#![allow(non_snake_case)]
use core::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, Interface, PWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, IPersistFile,
    STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, SLGP_RAWPATH,
    ShellLink,
};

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

struct LnkInfo {
    target: String,
    ok: bool, // IPersistFile::Load 成功即 true
}

fn parse_lnk(path: &Path) -> LnkInfo {
    let mut info = LnkInfo { target: String::new(), ok: false };
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return info };
        let Ok(pf) = link.cast::<IPersistFile>() else { return info };
        let wide = HSTRING::from(path.as_os_str().to_string_lossy().as_ref());
        if pf.Load(&wide, STGM_READ).is_err() {
            return info; // ok=false：加载报错
        }
        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            info.target = String::from_utf16_lossy(&buf[..end]);
        }
        info.ok = true;
    }
    info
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

// 显示名：文件名去掉 .lnk 后缀
fn display_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        .trim_end_matches('.').to_string()
        .trim_end_matches(".lnk").to_string()
        .trim_end_matches(".LNK").to_string()
}

fn main() {
    println!("=== A4 探针 3：失效判定与过滤规则（只输出计数） ===");
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    let user_dir = known_folder(&FOLDERID_Programs);
    let common_dir = known_folder(&FOLDERID_CommonPrograms);
    let mut files = vec![];
    if let Some(d) = &user_dir { walk_lnk(d, &mut files); }
    if let Some(d) = &common_dir { walk_lnk(d, &mut files); }

    // ---------- 6.3 失效判定 ----------
    let mut total = 0usize;
    let mut lnk_missing = 0usize;      // .lnk 文件本身不存在（本枚举场景恒 0）
    let mut load_err = 0usize;         // IShellLinkW/IPersistFile 加载报错
    let mut empty_target = 0usize;     // 加载成功但目标路径为空
    let mut target_missing = 0usize;   // 目标非空且目标文件不存在
    let mut target_ok = 0usize;        // 目标非空且目标文件存在
    let mut load_err_but_has_target = 0usize; // 加载报错且"目标非空且目标文件存在"（逻辑上应为 0）

    let mut sys_names: Vec<String> = vec![]; // 系统自带条目样例（目标位于 C:\Windows\）
    let mut records: Vec<(String, bool, String)> = vec![]; // (显示名, 是否系统自带, 目标)

    for f in &files {
        total += 1;
        let exists_lnk = f.exists();
        let info = parse_lnk(f);
        let name = display_name(f);
        let is_sys = info.target.to_lowercase().starts_with("c:\\windows\\");
        if is_sys {
            let tgt_file = Path::new(&info.target).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            sys_names.push(format!("{} -> {}", name, tgt_file));
        }
        records.push((name, is_sys, info.target.clone()));
        if !exists_lnk { lnk_missing += 1; }
        if !info.ok {
            load_err += 1;
            if !info.target.is_empty() && Path::new(&info.target).exists() { load_err_but_has_target += 1; }
            continue;
        }
        if info.target.is_empty() { empty_target += 1; continue; }
        if Path::new(&info.target).exists() { target_ok += 1; } else { target_missing += 1; }
    }

    let invalid_total = lnk_missing + target_missing; // 6.3 快捷方式失效判定
    println!("\n[失效判定 6.3]");
    println!("  枚举 .lnk 总数: {}", total);
    println!("  失效总数（6.3 规则）: {}", invalid_total);
    println!("    其中 .lnk 文件不存在: {}", lnk_missing);
    println!("    其中 目标路径非空但目标文件不存在: {}", target_missing);
    println!("  目标路径为空: {}", empty_target);
    println!("  IShellLinkW 加载报错（无论目标）: {}", load_err);
    println!("  加载报错 且 目标非空且目标文件存在: {}", load_err_but_has_target);
    println!("  （W3 报告基准：43 失效 / 3 空目标）");
    println!("  目标存在且加载成功（健康条目）: {}", target_ok);

    // ---------- 6.3 过滤规则 ----------
    println!("\n[过滤规则 6.3]（名称子串匹配，不区分大小写）");
    let kw63 = ["卸载", "uninstall", "帮助", "help", "readme", "许可证", "license"];
    let words = ["setup", "install", "update", "upgrade", "uninstall", "卸载", "帮助", "help", "readme", "文档", "license", "许可"];

    let filtered: Vec<&(String, bool, String)> = records.iter()
        .filter(|(n, _, _)| {
            let ln = n.to_lowercase();
            kw63.iter().any(|k| ln.contains(&k.to_lowercase()))
        })
        .collect();
    println!("  按 6.3 关键词表（卸载/uninstall/帮助/help/readme/许可证/license）被过滤: {} 条", filtered.len());
    let sys_filtered: Vec<String> = filtered.iter().filter(|(_, s, _)| *s == true).map(|(n, _, _)| n.clone()).collect();

    println!("  其中系统自带（目标位于 C:\\Windows\\）被过滤: {} 条 {:?}", sys_filtered.len(), sys_filtered);

    println!("  各关键词分别命中:");
    for w in words {
        let c = records.iter().filter(|(n, _, _)| n.to_lowercase().contains(&w.to_lowercase())).count();
        println!("    {:?}: {} 条", w, c);
    }

    // 系统自带条目全部展示（用于误伤/漏网分析，数量少且均为 Windows 组件）
    println!("\n[系统自带条目清单]（目标位于 C:\\Windows\\ 下的条目，显示名 -> 目标文件名）:");
    for s in &sys_names {
        println!("    {}", s);
    }

    // 系统自带条目里含扩展关键词但未被 6.3 过滤的（漏网分析用）
    println!("\n[系统自带条目中含扩展关键词而未被 6.3 过滤的] :");
    let mut any = false;
    for (n, is_sys, _) in &records {
        if !*is_sys { continue; }
        let ln = n.to_lowercase();
        for w in ["setup", "install", "update", "upgrade", "文档"] {
            if ln.contains(w) && !kw63.iter().any(|k| ln.contains(&k.to_lowercase())) {
                println!("    {:?} -> 命中 {:?}", n, w);
                any = true;
            }
        }
    }
    if !any {
        println!("    （无）");
    }

    println!("\n=== 探针 3 结束 ===");
}
