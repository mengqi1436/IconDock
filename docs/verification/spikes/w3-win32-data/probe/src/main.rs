// W3 探针：验证 IconDock 需要的 Win32 数据获取全部可行，并测耗时。
// 无任何图形界面：不创建窗口、不弹 UAC、不写注册表、只读不写。
#![allow(non_snake_case)]

use core::ffi::c_void;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use windows::core::{w, HSTRING, Interface, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, RECT, SIZE};
use windows::Win32::Globalization::{CompareStringEx, CSTR_EQUAL, COMPARE_STRING_FLAGS, SORT_STRINGSORT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDIBits, GetMonitorInfoW, GetObjectW,
    MonitorFromWindow, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, IPersistFile,
    IBindCtx, STGM_READ,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_Programs, BHID_SFObject, IEnumIDList, IShellFolder,
    IShellItem, IShellItemImageFactory, IShellLinkW, KF_FLAG_DEFAULT, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS,
    SHCreateItemFromParsingName, SHGDN_FORPARSING, SHGDN_NORMAL, SHGetKnownFolderPath,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SLGP_RAWPATH, ShellLink, StrRetToBufW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowRect, GA_ROOT,
};

// ---------- 计时工具 ----------
struct Step(Instant);
impl Step {
    fn new() -> Self {
        Step(Instant::now())
    }
    fn ms(&self) -> String {
        format!("{:.2}", self.0.elapsed().as_secs_f64() * 1000.0)
    }
}

// ---------- 已知文件夹 ----------
fn known_folder(guid: &windows::core::GUID) -> (Option<PathBuf>, String) {
    let t = Step::new();
    unsafe {
        match SHGetKnownFolderPath(guid, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let path = pwstr_to_string(p);
                CoTaskMemFree(Some(p.as_ptr() as *const c_void));
                (Some(PathBuf::from(&path)), t.ms())
            }
            Err(e) => (None, format!("失败({:#x}), 耗时 {}ms", e.code().0 as u32, t.ms())),
        }
    }
}

unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.as_ptr().is_null() {
        String::new()
    } else {
        p.to_string().unwrap_or_default()
    }
}

// ---------- 递归收集 .lnk ----------
fn walk_lnk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        // 不跟随符号链接，避免环
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if md.is_dir() {
            walk_lnk(&p, out);
        } else if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
            out.push(p);
        }
    }
}

#[derive(Default, Clone)]
struct LnkInfo {
    target: String,
    args: String,
    workdir: String,
    icon: String,
    icon_index: i32,
    ok: bool,
}

// ---------- 解析单个 lnk ----------
fn parse_lnk(path: &Path) -> LnkInfo {
    let mut info = LnkInfo::default();
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return info };
        let Ok(pf) = link.cast::<IPersistFile>() else { return info };
        let wide = HSTRING::from(path.as_os_str().to_string_lossy().as_ref());
        if pf.Load(&wide, STGM_READ).is_err() {
            return info;
        }
        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            info.target = String::from_utf16_lossy(&buf[..end]);
        }
        if link.GetArguments(&mut buf).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            info.args = String::from_utf16_lossy(&buf[..end]);
        }
        if link.GetWorkingDirectory(&mut buf).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            info.workdir = String::from_utf16_lossy(&buf[..end]);
        }
        let mut idx = 0i32;
        if link.GetIconLocation(&mut buf, &mut idx).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            info.icon = String::from_utf16_lossy(&buf[..end]);
            info.icon_index = idx;
        }
        info.ok = true;
    }
    info
}

// ---------- 第 1 项：开始菜单快捷方式 ----------
struct LnkSummary {
    total: usize,
    parsed_ok: usize,
    load_fail: usize,
    target_missing: usize,
    empty_target: usize,
    ext_map: std::collections::BTreeMap<String, usize>,
    keyword_count: usize,
    system_target_count: usize,
    system_samples: Vec<String>,
    entries: Vec<(PathBuf, LnkInfo)>,
}

fn probe_start_menu() -> LnkSummary {
    let mut sum = LnkSummary {
        total: 0,
        parsed_ok: 0,
        load_fail: 0,
        target_missing: 0,
        empty_target: 0,
        ext_map: Default::default(),
        keyword_count: 0,
        system_target_count: 0,
        system_samples: vec![],
        entries: vec![],
    };
    let keywords = ["卸载", "uninstall", "帮助", "help", "readme", "许可证", "license"];

    let (user_dir, t_user) = known_folder(&FOLDERID_Programs);
    let (common_dir, t_common) = known_folder(&FOLDERID_CommonPrograms);
    println!(
        "  FOLDERID_Programs        = {:?}  耗时 {}ms",
        user_dir.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        t_user
    );
    println!(
        "  FOLDERID_CommonPrograms  = {:?}  耗时 {}ms",
        common_dir.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        t_common
    );

    let mut files = vec![];
    let t = Step::new();
    if let Some(d) = &user_dir {
        walk_lnk(d, &mut files);
    }
    if let Some(d) = &common_dir {
        walk_lnk(d, &mut files);
    }
    println!("  递归遍历 .lnk             = {} 个文件, 耗时 {}ms", files.len(), t.ms());

    let t = Step::new();
    for path in &files {
        sum.total += 1;
        let info = parse_lnk(path);
        if info.ok {
            sum.parsed_ok += 1;
        } else {
            sum.load_fail += 1;
            continue;
        }
        let lower_name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if keywords.iter().any(|k| lower_name.contains(k)) {
            sum.keyword_count += 1;
        }
        if info.target.is_empty() {
            sum.empty_target += 1;
            sum.ext_map.entry("<空目标>".into()).and_modify(|c| *c += 1).or_insert(1);
        } else {
            let exists = Path::new(&info.target).exists();
            if !exists {
                sum.target_missing += 1;
            }
            let ext = Path::new(&info.target)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .unwrap_or_else(|| "<无扩展名>".into());
            sum.ext_map.entry(ext).and_modify(|c| *c += 1).or_insert(1);
            // 系统自带样例：目标位于 C:\Windows 下，只收集目标文件名（Windows 组件名），不收集 lnk 名称
            if info.target.to_lowercase().starts_with("c:\\windows\\") {
                sum.system_target_count += 1;
                if let Some(fname) = Path::new(&info.target).file_name().map(|n| n.to_string_lossy().to_string()) {
                    if !sum.system_samples.contains(&fname) && sum.system_samples.len() < 8 {
                        sum.system_samples.push(fname);
                    }
                }
            }
        }
        sum.entries.push((path.clone(), info));
    }
    let n_parsed = (sum.parsed_ok + sum.load_fail) as f64;
    println!(
        "  解析全部 lnk              = 成功 {} / 失败 {}, 总耗时 {}ms, 平均 {:.3}ms/条",
        sum.parsed_ok,
        sum.load_fail,
        t.ms(),
        if n_parsed > 0.0 { t.0.elapsed().as_secs_f64() * 1000.0 / n_parsed } else { 0.0 }
    );
    sum
}

// ---------- 第 2 项：商店应用（AppsFolder）----------
struct StoreSummary {
    total: usize,
    packed: usize,   // 解析名含 '!'
    unpacked: usize, // 不含 '!'
    names: Vec<(String, String)>,
    packed_names: Vec<(String, String)>,
}

fn probe_apps_folder() -> Result<StoreSummary, String> {
    let t = Step::new();
    unsafe {
        // 取 FOLDERID_AppsFolder；虚拟文件夹在部分环境下 SHGetKnownFolderPath 会失败，
        // 回退到等价的 "shell:AppsFolder" 解析名
        let (apps_dir, t_apps) = known_folder(&FOLDERID_AppsFolder);
        let apps_path = match apps_dir {
            Some(p) => {
                let s = p.to_string_lossy().to_string();
                println!("  FOLDERID_AppsFolder = {}, 耗时 {}ms", s, t_apps);
                s
            }
            None => {
                println!("  SHGetKnownFolderPath(FOLDERID_AppsFolder) 失败({}), 回退 \"shell:AppsFolder\"", t_apps);
                "shell:AppsFolder".to_string()
            }
        };
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(apps_path), None::<&IBindCtx>)
            .map_err(|e| format!("SHCreateItemFromParsingName(AppsFolder) 失败: {}", e))?;
        let folder: IShellFolder = item
            .BindToHandler::<_, IShellFolder>(None::<&IBindCtx>, &BHID_SFObject)
            .map_err(|e| format!("BindToHandler(BHID_SFObject) 失败: {}", e))?;

        let mut enum_obj: Option<IEnumIDList> = None;
        let hr = folder.EnumObjects(
            HWND::default(),
            (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32,
            &mut enum_obj,
        );
        hr.ok().map_err(|e| format!("EnumObjects 失败: {}", e))?;
        let enumerator = enum_obj.ok_or("EnumObjects 未返回枚举器")?;

        let mut sum = StoreSummary { total: 0, packed: 0, unpacked: 0, names: vec![], packed_names: vec![] };
        let mut display_buf = [0u16; 2048];
        loop {
            let mut pidls: [*mut ITEMIDLIST; 64] = std::mem::zeroed();
            let mut fetched: u32 = 0;
            let hr = enumerator.Next(&mut pidls, Some(&mut fetched));
            if hr.is_err() {
                break;
            }
            if fetched == 0 {
                break;
            }
            for &pidl in &pidls[..fetched as usize] {
                sum.total += 1;
                // 显示名
                let mut strret: STRRET = std::mem::zeroed();
                if folder.GetDisplayNameOf(pidl, SHGDN_NORMAL, &mut strret).is_ok()
                    && StrRetToBufW(&mut strret, None, &mut display_buf).is_ok()
                {
                    let end = display_buf.iter().position(|&c| c == 0).unwrap_or(display_buf.len());
                    let name = String::from_utf16_lossy(&display_buf[..end]);
                    // 解析名（包族名!应用ID）
                    let mut strret2: STRRET = std::mem::zeroed();
                    if folder.GetDisplayNameOf(pidl, SHGDN_FORPARSING, &mut strret2).is_ok()
                        && StrRetToBufW(&mut strret2, None, &mut display_buf).is_ok()
                    {
                        let end2 = display_buf.iter().position(|&c| c == 0).unwrap_or(display_buf.len());
                        let parsing = String::from_utf16_lossy(&display_buf[..end2]);
                        if parsing.contains('!') {
                            sum.packed += 1;
                            if sum.packed_names.len() < 5 && parsing.starts_with("Microsoft.") {
                                sum.packed_names.push((name.clone(), parsing.clone()));
                            }
                            if sum.names.len() < 10 {
                                sum.names.push((name, parsing));
                            }
                        } else {
                            sum.unpacked += 1;
                        }
                    }
                }
                CoTaskMemFree(Some(pidl as *const c_void));
            }
            if fetched < 64 {
                break;
            }
        }
        println!("  总耗时 {}ms", t.ms());
        Ok(sum)
    }
}

// ---------- 第 3 项：图标提取 ----------
fn extract_icon(item_path: &str, out_png: &Path) -> Result<(u32, u32, u64, String, String), String> {
    // 返回 (宽, 高, PNG 字节数, 请求说明, 耗时ms)
    let t = Step::new();
    unsafe {
        // 商店应用的裸解析名（包族名!应用ID）桌面解析器定位不到（0x80070002），
        // 需挂 shell:AppsFolder\ 前缀；普通文件路径直接可用
        let mut last_err: Option<String> = None;
        let mut factory: Option<IShellItemImageFactory> = None;
        for path in [item_path.to_string(), format!("shell:AppsFolder\\{}", item_path)] {
            match SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&HSTRING::from(&path), None::<&IBindCtx>)
            {
                Ok(f) => {
                    factory = Some(f);
                    break;
                }
                Err(e) => {
                    last_err = Some(format!("{:#x}", e.code().0 as u32));
                }
            }
        }
        let factory = factory.ok_or_else(|| format!("无法创建 IShellItemImageFactory, HRESULT={}", last_err.unwrap_or_default()))?;

        let mut hbmp = None;
        let mut note = String::new();
        for &size in &[256u32, 192, 128, 96, 64, 48, 32] {
            match factory.GetImage(SIZE { cx: size as i32, cy: size as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) {
                Ok(h) => {
                    hbmp = Some(h);
                    note = format!("请求 {}px", size);
                    break;
                }
                Err(e) => {
                    note = format!("请求 {}px 失败({:#x})", size, e.code().0 as u32);
                }
            }
        }
        let hbmp = hbmp.ok_or_else(|| format!("所有尺寸均失败, 最后尝试: {}", note))?;

        // HBITMAP -> BITMAP 元信息
        let mut bm = BITMAP::default();
        let got = GetObjectW(hbmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
        let (w, h) = if got != 0 {
            (bm.bmWidth as u32, bm.bmHeight as u32)
        } else {
            let mut bmi = bmi32(0, 0);
            let hdc = CreateCompatibleDC(None);
            let r = GetDIBits(hdc, hbmp, 0, 0, None, &mut bmi, DIB_RGB_COLORS);
            let _ = DeleteDC(hdc);
            if r == 0 {
                DeleteObject(hbmp.into());
                return Err("GetObjectW 与 GetDIBits 都失败".into());
            }
            (bmi.bmiHeader.biWidth.unsigned_abs(), bmi.bmiHeader.biHeight.unsigned_abs())
        };
        if w == 0 || h == 0 {
            DeleteObject(hbmp.into());
            return Err("位图尺寸为 0".into());
        }

        // GetDIBits 拿 32 位 top-down BGRA
        let mut bmi = bmi32(w as i32, -(h as i32));
        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        let hdc = CreateCompatibleDC(None);
        let lines = GetDIBits(hdc, hbmp, 0, h, Some(pixels.as_mut_ptr() as *mut c_void), &mut bmi, DIB_RGB_COLORS);
        let _ = DeleteDC(hdc);
        DeleteObject(hbmp.into());
        if lines == 0 {
            return Err("GetDIBits 失败".into());
        }

        // BGRA -> RGBA；alpha 全 0 时强制不透明
        let all_zero_alpha = pixels.chunks_exact(4).all(|p| p[3] == 0);
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            if all_zero_alpha {
                p[3] = 255;
            }
        }

        // 编码 PNG
        let file = std::fs::File::create(out_png).map_err(|e| format!("创建 PNG 失败: {}", e))?;
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| format!("PNG header 失败: {}", e))?;
        writer.write_image_data(&pixels).map_err(|e| format!("PNG data 失败: {}", e))?;
        writer.finish().map_err(|e| format!("PNG finish 失败: {}", e))?;
        let bytes = std::fs::metadata(out_png).map(|m| m.len()).unwrap_or(0);
        Ok((w, h, bytes, note, t.ms()))
    }
}

fn bmi32(w: i32, h: i32) -> BITMAPINFO {
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: 0, // BI_RGB
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    bmi
}

// ---------- 第 4 项：只读 HideIcons ----------
fn read_hide_icons() -> String {
    unsafe {
        let sub = HSTRING::from("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
        let val = HSTRING::from("HideIcons");
        let mut hkey = HKEY::default();
        let err = RegOpenKeyExW(HKEY_CURRENT_USER, &sub, None, KEY_READ, &mut hkey);
        if err != ERROR_SUCCESS {
            return format!("打开键失败(WIN32_ERROR={})", err.0);
        }
        let mut ty = REG_VALUE_TYPE::default();
        let mut buf = [0u8; 64];
        let mut len = buf.len() as u32;
        let err = RegQueryValueExW(hkey, &val, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len));
        let _ = RegCloseKey(hkey);
        if err != ERROR_SUCCESS {
            if err == ERROR_FILE_NOT_FOUND {
                return "值不存在（系统默认显示桌面图标）".into();
            }
            return format!("查询失败(WIN32_ERROR={})", err.0);
        }
        if ty == REG_DWORD && len >= 4 {
            let v = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            format!("类型 REG_DWORD, 值 {} ({})", v, if v != 0 { "隐藏桌面图标" } else { "显示桌面图标" })
        } else if ty == REG_SZ {
            let u16buf: Vec<u16> = buf[..len as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let end = u16buf.iter().position(|&c| c == 0).unwrap_or(u16buf.len());
            format!("类型 REG_SZ, 值 \"{}\"", String::from_utf16_lossy(&u16buf[..end]))
        } else {
            format!("类型 {:?}, 原始前 {} 字节", ty.0, len)
        }
    }
}

// ---------- 第 5 项：显示器与缩放 ----------
static MONITOR_LIST: Mutex<Vec<(usize, RECT)>> = Mutex::new(Vec::new());

unsafe extern "system" fn monitor_callback(
    hmon: HMONITOR,
    _hdc: windows::Win32::Graphics::Gdi::HDC,
    rect: *mut RECT,
    _lparam: LPARAM,
) -> windows::core::BOOL {
    if !rect.is_null() {
        let ptr = hmon.0 as usize;
        MONITOR_LIST.lock().unwrap().push((ptr, *rect));
    }
    windows::core::BOOL(1)
}

fn probe_monitors() {
    unsafe {
        MONITOR_LIST.lock().unwrap().clear();
        let t = Step::new();
        let ok = EnumDisplayMonitors(None, None, Some(monitor_callback), LPARAM(0));
        println!("  EnumDisplayMonitors 返回 {}, 耗时 {}ms", ok.0, t.ms());
        for (i, (ptr, rect)) in MONITOR_LIST.lock().unwrap().iter().enumerate() {
            let hmon = HMONITOR(*ptr as *mut c_void);
            let mut miex = MONITORINFOEXW::default();
            miex.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            let got_info = GetMonitorInfoW(hmon, &mut miex as *mut _ as *mut MONITORINFO);
            let device = String::from_utf16_lossy(&miex.szDevice).trim_end_matches('\0').to_string();
            let mut dpi_x = 0u32;
            let mut dpi_y = 0u32;
            let dpi_res = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let scale = if dpi_x > 0 { dpi_x * 100 / 96 } else { 0 };
            println!(
                "  显示器 #{}: {} info={} 矩形=({},{},{},{}) {}x{}, 有效DPI={}x{} ({}%), GetDpiForMonitor={}",
                i + 1,
                device,
                got_info.0,
                rect.left, rect.top, rect.right, rect.bottom,
                rect.right - rect.left, rect.bottom - rect.top,
                dpi_x, dpi_y, scale,
                if dpi_res.is_ok() { "成功" } else { "失败" }
            );
        }
    }
}

// ---------- 第 6 项：全屏检测 ----------
fn is_foreground_fullscreen() -> (bool, String, String, String) {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return (false, "(无前台窗口)".into(), String::new(), String::new());
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let shell = GetShellWindow();
        let mut name_buf = [0u16; 128];
        let n = GetClassNameW(root, &mut name_buf);
        let class = String::from_utf16_lossy(&name_buf[..n.max(0) as usize]);
        // 排除桌面 shell 窗口与任务栏
        if !shell.is_invalid() && root == shell {
            return (false, format!("桌面 shell 窗口(类名 {})", class), String::new(), String::new());
        }
        if class == "Shell_TrayWnd" {
            return (false, "任务栏".into(), String::new(), String::new());
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return (false, "GetWindowRect 失败".into(), String::new(), String::new());
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut miex = MONITORINFOEXW::default();
        miex.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut miex as *mut _ as *mut MONITORINFO).as_bool() {
            return (false, "GetMonitorInfoW 失败".into(), String::new(), String::new());
        }
        let m = &miex.monitorInfo.rcMonitor;
        let covers = rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom;
        (
            covers,
            format!("前台窗口类名={}", class),
            format!("窗口矩形=({},{},{},{})", rect.left, rect.top, rect.right, rect.bottom),
            format!("所在显示器矩形=({},{},{},{})", m.left, m.top, m.right, m.bottom),
        )
    }
}

// ---------- 第 7 项：中文拼音排序 ----------
fn sort_zh(items: &[&str], flags: COMPARE_STRING_FLAGS) -> Vec<String> {
    let mut v: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    v.sort_by(|a, b| {
        let wa: Vec<u16> = a.encode_utf16().collect();
        let wb: Vec<u16> = b.encode_utf16().collect();
        let r = unsafe { CompareStringEx(w!("zh-CN"), flags, &wa, &wb, None, None, None) };
        if r.0 < CSTR_EQUAL.0 {
            Ordering::Less
        } else if r.0 > CSTR_EQUAL.0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    v
}

fn probe_sort() {
    let items = ["微信", "WeChat", "阿里云盘", "网易云音乐", "百度网盘", "7-Zip", "QQ", "Visual Studio Code", "钉钉"];
    let t0 = Step::new();
    let default_order = sort_zh(&items, COMPARE_STRING_FLAGS(0));
    let t_default = t0.ms();
    let t1 = Step::new();
    let stringsort_order = sort_zh(&items, SORT_STRINGSORT);
    let t_stringsort = t1.ms();
    println!("  默认标志(0)        结果: {}  (9 串排序 {}ms)", default_order.join(" | "), t_default);
    println!("  SORT_STRINGSORT    结果: {}  (9 串排序 {}ms)", stringsort_order.join(" | "), t_stringsort);
}

// ---------- 第 8/9 项：静态确认（不调用）----------
fn print_static_confirmations() {
    println!("  [8] 以管理员启动 / 关机 / 锁定 / 睡眠 —— 仅确认签名与 feature，不调用：");
    println!("      ShellExecuteExW   UI/Shell/mod.rs:4459  (pexecinfo: *mut SHELLEXECUTEINFOW) -> Result<()>");
    println!("        runas 填法: SHELLEXECUTEINFOW.lpVerb = \"runas\", lpFile = 程序路径, fMask = SEE_MASK_DEFAULT(0), nShow = SW_SHOWNORMAL(1)");
    println!("      ExitWindowsEx     System/Shutdown/mod.rs:23  (uflags: EXIT_WINDOWS_FLAGS, dwreason: SHUTDOWN_REASON) -> Result<()>");
    println!("        EWX_LOGOFF(0) / EWX_SHUTDOWN(1) / EWX_REBOOT(2)");
    println!("      InitiateShutdownW System/Shutdown/mod.rs:37  (lpmachinename, lpmessage, dwgraceperiod: u32, dwshutdownflags: SHUTDOWN_FLAGS, dwreason: SHUTDOWN_REASON) -> u32");
    println!("        SHUTDOWN_RESTART(4) / SHUTDOWN_SHUTDOWN(1)");
    println!("      LockWorkStation   System/Shutdown/mod.rs:82  () -> Result<()>");
    println!("      SetSuspendState   System/Power/mod.rs:511  (bhibernate: u8, bforce: u8, bwakeupeventsdisabled: u8) -> u8");
    println!("        睡眠 = (0,0,0)；休眠 = (1,0,0)");
    println!("      IsPwrSuspendAllowed(93) / IsPwrHibernateAllowed(83) / IsPwrShutdownAllowed(88)  System/Power/mod.rs  () -> u8");
    println!("  [9] 系统工具启动方式 —— 仅确认，不启动，统一用 ShellExecuteExW(lpFile = 下表值, lpParameters = 空, nShow = SW_SHOWNORMAL)：");
    println!("      此电脑       lpFile = \"::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\"");
    println!("      回收站       lpFile = \"::{{645FF040-5081-101B-9F08-00AA002F954E}}\"");
    println!("      控制面板     lpFile = \"control.exe\"（或 shell:::{{26EE0668-A00A-44D7-9371-BEB064C98683}}）");
    println!("      设置         lpFile = \"ms-settings:\"（子页如 ms-settings:display / ms-settings:network）");
    println!("      任务管理器   lpFile = \"taskmgr.exe\"");
    println!("      运行         lpFile = \"shell:::{{2559A1F3-21D7-11D4-BDAF-00104B60C9C1}}\"");
    println!("      网络连接     lpFile = \"shell:::{{992CFFA0-F557-101A-88EC-00DD010CCC48}}\"（或 ncpa.cpl / ms-settings:network）");
    println!("      显示桌面     lpFile = \"explorer.exe\", lpParameters = \"shell:::{{3080F90D-D7AD-11D9-BD98-0000947B0257}}\"");
    println!("      （CLSID 也可走 explorer.exe /e,::{{CLSID}} 参数形式，同为 ShellExecuteExW 启动 explorer）");
}

// ---------- main ----------
fn main() {
    println!("=== IconDock W3 Win32 数据探针 ===");
    let dpi_ok = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    println!("SetProcessDpiAwarenessContext(PER_MONITOR_V2) = {}", if dpi_ok.is_ok() { "成功" } else { "失败(已设置或被清单固定)" });
    let coinit = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    println!("CoInitializeEx(STA) = 0x{:x}", coinit.0 as u32);

    // [4] HideIcons 前置读取（运行前）
    println!("\n[4] HideIcons（运行前读取，只读）: {}", read_hide_icons());

    // [1] 开始菜单快捷方式
    println!("\n[1] 开始菜单快捷方式枚举:");
    let t = Step::new();
    let lnk = probe_start_menu();
    let t_total = t.ms();
    println!("  总计 {} 条；加载成功 {} 条；加载失败 {} 条", lnk.total, lnk.parsed_ok, lnk.load_fail);
    println!("  目标为空（MSI 广告/商店代理类，需其他启动方式）: {} 条", lnk.empty_target);
    println!("  目标已不存在: {} 条", lnk.target_missing);
    println!("  目标扩展名分布: {:?}", lnk.ext_map);
    println!("  名字含 卸载/uninstall/帮助/help/readme/许可证/license: {} 条", lnk.keyword_count);
    println!("  目标位于 C:\\Windows（Windows 组件条目）: {} 条", lnk.system_target_count);
    if !lnk.system_samples.is_empty() {
        println!("  系统组件目标文件名样例（仅目标文件名，不含 lnk 名称与完整路径）:");
        println!("    {}", lnk.system_samples.join(", "));
    }
    println!("  第 1 项总耗时 {}ms", t_total);

    // [2] 商店应用
    println!("\n[2] 商店应用（shell:AppsFolder）枚举:");
    let apps = probe_apps_folder();
    match &apps {
        Ok(sum) => {
            println!(
                "  总条目 {}；解析名含 \"!\"（打包应用）{} 条；不含 \"!\"（其他注册项）{} 条",
                sum.total, sum.packed, sum.unpacked
            );
            let samples: Vec<String> = sum.packed_names.iter().map(|(n, p)| format!("{} [{}]", n, p)).collect();
            if !samples.is_empty() {
                println!("  系统自带样例（Microsoft.* 包族名，仅此类展示）: {}", samples.join("; "));
            }
        }
        Err(e) => println!("  失败: {}", e),
    }

    // [3] 图标提取
    println!("\n[3] 图标提取（优先 256px，SIIGBF_ICONONLY|SIIGBF_BIGGERSIZEOK，失败降级重试）:");
    let icons_dir = PathBuf::from("icons");
    let _ = std::fs::create_dir_all(&icons_dir);
    // 开始菜单条目：前 5 个解析成功且目标存在
    let mut picked_lnk = 0;
    for (path, info) in &lnk.entries {
        if picked_lnk >= 5 {
            break;
        }
        if !info.ok || info.target.is_empty() {
            continue;
        }
        let out = icons_dir.join(format!("lnk_{:02}.png", picked_lnk));
        match extract_icon(&path.to_string_lossy(), &out) {
            Ok((w, h, bytes, note, ms)) => {
                println!("  lnk#{}   {} -> {}x{} {} 字节, {}, {}ms", picked_lnk, out.display(), w, h, bytes, note, ms);
                picked_lnk += 1;
            }
            Err(e) => println!("  lnk#{}   失败: {}", picked_lnk, e),
        }
    }
    // 商店条目：前 5 个打包应用（解析名含 '!'），图标文件不关联名称
    let mut picked_store = 0;
    if let Ok(sum) = &apps {
        let mut seen = std::collections::HashSet::new();
        let mut candidates: Vec<String> = vec![];
        for (_, parsing) in sum.packed_names.iter().chain(sum.names.iter()) {
            if parsing.contains('!') && seen.insert(parsing.clone()) {
                candidates.push(parsing.clone());
            }
        }
        for parsing in candidates {
            if picked_store >= 5 {
                break;
            }
            let out = icons_dir.join(format!("store_{:02}.png", picked_store));
            match extract_icon(&parsing, &out) {
                Ok((w, h, bytes, note, ms)) => {
                    println!("  store#{} -> {} {}x{} {} 字节, {}, {}ms（条目以解析名引用，不展示名称）",
                        picked_store, out.display(), w, h, bytes, note, ms);
                    picked_store += 1;
                }
                Err(e) => println!("  store#{} 失败: {}", picked_store, e),
            }
        }
    }

    // [4] HideIcons 后置读取
    println!("\n[4] HideIcons（运行后读取）: {}", read_hide_icons());

    // [5] 显示器
    println!("\n[5] 显示器与缩放:");
    probe_monitors();

    // [6] 全屏检测
    println!("\n[6] 全屏检测（单次采样，不改动前台窗口）:");
    let t = Step::new();
    let (full, detail, wr, mr) = is_foreground_fullscreen();
    println!("  判定 = {}；{}；{}；{}；耗时 {}ms", full, detail, wr, mr, t.ms());
    println!("  （已知局限：无边框最大化窗口与真全屏的矩形可能相同，朴素矩形比较无法区分）");

    // [7] 排序
    println!("\n[7] 中文排序（CompareStringEx, locale = zh-CN）:");
    probe_sort();

    // [8][9]
    println!("\n[8][9] API 签名与启动方式确认（静态说明，未调用）:");
    print_static_confirmations();

    println!("\n=== 探针结束 ===");
}
