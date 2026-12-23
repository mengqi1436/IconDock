// A1 探针 A：条目启动路径验证。
// 子命令 lnk   : 在 cwd 下生成 run-lnk/，用 IShellLinkW+IPersistFile 生成三个 .lnk，
//                按 .lnk 文件本身用 ShellExecuteExW 启动（cmd 以 SW_HIDE 运行，无可见窗口）：
//                (a) 指向 cmd.exe，绝对路径写 marker_a.txt
//                (b) 指向 cmd.exe，相对路径写 marker_b.txt，.lnk 工作目录为 run-lnk/wd_b
//                (c) 指向不存在的目标，SEE_MASK_FLAG_NO_UI 启动，记录返回值与错误码
// 子命令 store : 先过五条件空闲门控，再分别以
//                方式一 ShellExecuteExW(lpFile="shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
//                方式二 IApplicationActivationManager::ActivateApplication
//                启动计算器，确认进程出现后立即终止。门控不通过打印 BLOCKED: user active 并退出码 3。

use std::path::Path;
use std::time::Duration;

use windows::core::{HSTRING, Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    COINIT_DISABLE_OLE1DDE, IPersistFile, STGM,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, IShellLinkW, ShellExecuteExW,
    ShellLink, SHELLEXECUTEINFOW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    let mode = std::env::args().nth(1).unwrap_or_default();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    match mode.as_str() {
        "lnk" => run_lnk(),
        "store" => run_store(),
        _ => {
            eprintln!("用法: probe-launch.exe lnk|store");
            2
        }
    }
}

// ---------------------------------------------------------------------------
// .lnk 部分
// ---------------------------------------------------------------------------

/// 用 IShellLinkW + IPersistFile 生成一个 .lnk。
fn make_lnk(target: &str, args: &str, workdir: &str, save_to: &Path) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        if !args.is_empty() {
            link.SetArguments(&HSTRING::from(args))?;
        }
        if !workdir.is_empty() {
            link.SetWorkingDirectory(&HSTRING::from(workdir))?;
        }
        // SW_HIDE：启动时控制台窗口不出现（不打扰正在用机器的用户）
        let _ = link.SetShowCmd(SW_HIDE);
        let pf: IPersistFile = link.cast()?;
        pf.Save(&HSTRING::from(save_to.as_os_str()), true)
    }
}

/// 读回 .lnk 的参数与工作目录，证明写入成功。
fn read_back(p: &Path, tag: &str) {
    unsafe {
        let link: IShellLinkW = match CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) {
            Ok(l) => l,
            Err(e) => {
                println!("读回 {} 失败：CoCreateInstance {:?}", tag, e);
                return;
            }
        };
        let pf: IPersistFile = match link.cast() {
            Ok(v) => v,
            Err(e) => {
                println!("读回 {} 失败：cast {:?}", tag, e);
                return;
            }
        };
        if let Err(e) = pf.Load(&HSTRING::from(p.as_os_str()), STGM(0)) {
            println!("读回 {} 失败：Load {:?}", tag, e);
            return;
        }
        let mut args = [0u16; 1024];
        let mut wd = [0u16; 260];
        let args_s = link
            .GetArguments(&mut args)
            .ok()
            .map(|_| String::from_utf16_lossy(&args).trim_matches('\0').to_string());
        let wd_s = link
            .GetWorkingDirectory(&mut wd)
            .ok()
            .map(|_| String::from_utf16_lossy(&wd).trim_matches('\0').to_string());
        println!(
            "读回 {}：参数={:?}，工作目录={:?}",
            tag,
            args_s.unwrap_or_default(),
            wd_s.unwrap_or_default()
        );
    }
}

/// 按 .lnk 文件本身 ShellExecuteExW 启动。返回 (是否成功, GetLastError, 是否等到进程退出)。
fn exec_lnk_wait(lnk: &Path, no_ui: bool) -> (bool, u32, Option<bool>) {
    let wide = HSTRING::from(lnk.as_os_str());
    unsafe {
        let mut mask = SEE_MASK_NOCLOSEPROCESS;
        if no_ui {
            mask = mask | SEE_MASK_FLAG_NO_UI;
        }
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: mask,
            lpFile: PCWSTR(wide.as_ptr()),
            nShow: SW_HIDE.0 as i32,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut sei).is_ok();
        let err = GetLastError();
        let mut waited = None;
        if ok && !sei.hProcess.is_invalid() {
            let r = WaitForSingleObject(sei.hProcess, 15000);
            waited = Some(r == WAIT_OBJECT_0);
            let _ = CloseHandle(sei.hProcess);
        }
        (ok, err.0, waited)
    }
}

fn check_marker(p: &Path, what: &str) {
    match std::fs::read_to_string(p) {
        Ok(s) => println!(
            "{} 存在，内容={:?}，trim 后 == \"ok\" → {}",
            what,
            s,
            s.trim() == "ok"
        ),
        Err(e) => println!("{} 不存在：{:?}", what, e),
    }
}

fn run_lnk() -> i32 {
    let run_dir = std::env::current_dir().unwrap().join("run-lnk");
    let wd_b = run_dir.join("wd_b");
    std::fs::create_dir_all(&wd_b).unwrap();
    let marker_a = run_dir.join("marker_a.txt");
    let marker_b = wd_b.join("marker_b.txt");
    let _ = std::fs::remove_file(&marker_a);
    let _ = std::fs::remove_file(&marker_b);
    let _ = std::fs::remove_file(run_dir.join("marker_b.txt"));

    println!("== 步骤1：IShellLinkW + IPersistFile::Save 生成三个 .lnk 到 {}", run_dir.display());
    let cmd = "C:\\Windows\\System32\\cmd.exe";
    let arg_a = format!("/c echo ok>{}", marker_a.display());
    let path_a = run_dir.join("case_a.lnk");
    let arg_b = "/c echo ok>marker_b.txt";
    let path_b = run_dir.join("case_b.lnk");
    let path_c = run_dir.join("case_c.lnk");
    let r_a = make_lnk(cmd, &arg_a, "", &path_a);
    let r_b = make_lnk(cmd, arg_b, &wd_b.to_string_lossy(), &path_b);
    let r_c = make_lnk("C:\\icondock-nonexistent-dir\\target_missing.exe", "", "", &path_c);
    println!(
        "生成结果 a={} b={} c={}（错误：{:?} {:?} {:?}）",
        r_a.is_ok(),
        r_b.is_ok(),
        r_c.is_ok(),
        r_a.err(),
        r_b.err(),
        r_c.err()
    );
    read_back(&path_a, "case_a.lnk");
    read_back(&path_b, "case_b.lnk");

    println!("== 步骤2：按 .lnk 本身启动 (a)（lpFile=case_a.lnk，参数含绝对路径重定向）");
    let (ok, err, waited) = exec_lnk_wait(&path_a, false);
    println!("case_a: ShellExecuteExW ok={} get_last_error={} 等到进程退出={:?}", ok, err, waited);
    std::thread::sleep(Duration::from_millis(800));
    check_marker(&marker_a, "case_a marker_a.txt");

    println!("== 步骤3：按 .lnk 本身启动 (b)（.lnk 工作目录=wd_b，命令用相对路径写文件）");
    let (ok, err, waited) = exec_lnk_wait(&path_b, false);
    println!("case_b: ShellExecuteExW ok={} get_last_error={} 等到进程退出={:?}", ok, err, waited);
    std::thread::sleep(Duration::from_millis(800));
    check_marker(&marker_b, "case_b wd_b\\marker_b.txt");
    if run_dir.join("marker_b.txt").exists() {
        println!("case_b 异常：marker_b.txt 出现在 .lnk 所在目录而非工作目录（工作目录未生效）");
    } else {
        println!("case_b：.lnk 所在目录无 marker_b.txt（排除假阳性）");
    }

    println!("== 步骤4：启动 (c)（目标不存在，SEE_MASK_FLAG_NO_UI，不弹错误对话框）");
    let (ok, err, waited) = exec_lnk_wait(&path_c, true);
    println!(
        "case_c: ShellExecuteExW ok={} get_last_error={} 等到进程退出={:?}（期望 ok=false 且错误码为文件未找到类）",
        ok, err, waited
    );
    0
}

// ---------------------------------------------------------------------------
// 商店应用部分
// ---------------------------------------------------------------------------

/// 枚举进程，返回所有名字匹配计算器的 PID。
fn find_calc_pids() -> Option<Vec<u32>> {
    const NAMES: [&str; 3] = ["CalculatorApp.exe", "Calculator.exe", "CalculatorRC.exe"];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Vec::new();
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if NAMES.iter().any(|n| name.eq_ignore_ascii_case(n)) {
                    found.push(entry.th32ProcessID);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        if found.is_empty() { None } else { Some(found) }
    }
}

fn kill_all(pids: &[u32]) {
    for pid in pids {
        unsafe {
            match OpenProcess(PROCESS_TERMINATE, false, *pid) {
                Ok(h) => {
                    let r = TerminateProcess(h, 1);
                    println!("终止 pid={} → {:?}（TerminateProcess 返回 {:?}）", pid, r.is_ok(), r.is_ok());
                    let _ = CloseHandle(h);
                }
                Err(e) => println!("终止 pid={} 失败：OpenProcess {:?}", pid, e),
            }
        }
    }
}

fn wait_gone(max_ms: u64) {
    for _ in 0..(max_ms / 100) {
        if find_calc_pids().is_none() {
            println!("确认：计算器进程已全部退出");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("警告：{} ms 内未确认计算器进程退出", max_ms);
}

fn activate_calc() -> windows::core::Result<u32> {
    unsafe {
        let mam: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)?;
        mam.ActivateApplication(
            &HSTRING::from("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            &HSTRING::from(""),
            windows::Win32::UI::Shell::AO_NONE,
        )
    }
}

fn run_store() -> i32 {
    println!("=== A1 探针 A（store）：pid={}，先过五条件门控（不创建任何窗口）", std::process::id());
    if !gate::wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    println!("== 方式一：ShellExecuteExW，lpFile=\"shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App\"");
    let wide = HSTRING::from("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
    let (ok, err) = unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(wide.as_ptr()),
            nShow: SW_HIDE.0 as i32,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut sei).is_ok();
        let err = GetLastError();
        if ok && !sei.hProcess.is_invalid() {
            let _ = CloseHandle(sei.hProcess);
        }
        (ok, err)
    };
    println!("方式一 ShellExecuteExW ok={} get_last_error={}", ok, err);
    let mut p1 = None;
    for _ in 0..50 {
        if let Some(pids) = find_calc_pids() {
            p1 = Some(pids);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    match p1 {
        Some(pids) => {
            println!("方式一确认启动：发现计算器进程 pid={:?} → 立即终止", pids);
            kill_all(&pids);
        }
        None => println!("方式一：5 秒内未发现计算器进程（启动未被确认）"),
    }
    wait_gone(5000);

    println!("== 方式二：IApplicationActivationManager::ActivateApplication");
    let r: windows::core::Result<u32> = activate_calc();
    match r {
        Ok(pid) => {
            println!("方式二 ActivateApplication 返回 pid={}", pid);
            let mut confirmed = false;
            for _ in 0..50 {
                if let Some(pids) = find_calc_pids() {
                    println!(
                        "方式二确认启动：发现计算器进程 pid={:?}，返回的 pid={} 在列表中={}",
                        pids,
                        pid,
                        pids.contains(&pid)
                    );
                    kill_all(&pids);
                    confirmed = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if !confirmed {
                println!("方式二：ActivateApplication 返回 pid={} 但 5 秒内未发现进程", pid);
            }
        }
        Err(e) => println!("方式二失败：ActivateApplication 返回 {:?}", e),
    }
    wait_gone(5000);
    println!("== store 模式完成");
    0
}

// ---------------------------------------------------------------------------
// 门控 v3：逐字复制自 icondock-spike/g1-runtime-logic/probe/src/main.rs 的
// wait_user_idle 及其依赖的 Win32 辅助函数（五条件：键鼠空闲>=45s + 前台非全屏 +
// 手柄无输入 + 前台非提升权限，连续 45 秒；上限 60 分钟）。
// ---------------------------------------------------------------------------
mod gate {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
        GetWindowThreadProcessId,
    };

    pub fn user_idle_ms() -> Option<u32> {
        unsafe {
            let mut info = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if GetLastInputInfo(&mut info).as_bool() {
                Some(GetTickCount().wrapping_sub(info.dwTime))
            } else {
                None
            }
        }
    }

    pub fn foreground_hwnd() -> isize {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() { 0 } else { h.0 as isize }
        }
    }

    pub fn window_class_name(hwnd: isize) -> String {
        if hwnd == 0 {
            return String::new();
        }
        unsafe {
            let mut buf = [0u16; 96];
            let n = GetClassNameW(HWND(hwnd as _), &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn foreground_classname() -> Option<String> {
        let h = foreground_hwnd();
        if h == 0 { None } else { Some(window_class_name(h)) }
    }

    pub fn xinput_baseline(base: &mut [u32; 4]) -> usize {
        let mut connected = 0;
        for (i, slot) in base.iter_mut().enumerate() {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i as u32, &mut st) };
            if err == 0 {
                *slot = st.dwPacketNumber;
                connected += 1;
            } else {
                *slot = 0;
            }
        }
        connected
    }

    pub fn xinput_changed(base: &mut [u32; 4]) -> Option<usize> {
        for i in 0..4u32 {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i, &mut st) };
            if err == 0 && st.dwPacketNumber != base[i as usize] {
                base[i as usize] = st.dwPacketNumber;
                return Some(i as usize);
            }
        }
        None
    }

    pub fn foreground_is_elevated() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let ph = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(p) => p,
                Err(_) => return true,
            };
            let mut tok = HANDLE::default();
            if OpenProcessToken(ph, TOKEN_QUERY, &mut tok).is_err() {
                let _ = CloseHandle(ph);
                return true;
            }
            let mut elev: i32 = 0;
            let mut ret: u32 = 0;
            let ok = GetTokenInformation(
                tok,
                TokenElevation,
                Some(&mut elev as *mut i32 as _),
                std::mem::size_of::<i32>() as u32,
                &mut ret,
            )
            .is_ok();
            let _ = CloseHandle(tok);
            let _ = CloseHandle(ph);
            !ok || elev != 0
        }
    }

    pub fn foreground_is_fullscreen() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            if h == GetShellWindow() || h == GetDesktopWindow() {
                return false;
            }
            let mut buf = [0u16; 96];
            let n = GetClassNameW(h, &mut buf);
            let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if cls == "Shell_TrayWnd" || cls == "Progman" {
                return false;
            }
            let mut r = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(h, &mut r).is_err() {
                return false;
            }
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO::default();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return false;
            }
            let m = mi.rcMonitor;
            r.left == m.left && r.top == m.top && r.right == m.right && r.bottom == m.bottom
        }
    }

    pub fn wait_user_idle() -> bool {
        // 门控 v4：本探针不注入输入，按任务要求去掉"前台非提升权限"检查。
        // 保留四条：键鼠连续空闲>=45s + 前台非全屏 + 手柄无输入；上限 20 分钟。
        let deadline = Instant::now() + Duration::from_secs(1200);
        let mut clean_since = Instant::now();
        let mut prev_idle: u32 = u32::MAX;
        let mut xinput_base = [0u32; 4];
        let connected = xinput_baseline(&mut xinput_base);
        println!(
            "[gate] 门控 v4 启动：键鼠空闲>=45s + 前台非全屏 + 手柄无输入（已连接手柄 {} 个），上限 20 分钟",
            connected
        );
        loop {
            let mut reset_reason: Option<String> = None;
            let idle = user_idle_ms().unwrap_or(0);
            if idle < prev_idle {
                reset_reason = Some(format!("键鼠输入（最后输入距今 {} ms）", idle));
            }
            prev_idle = idle;
            if reset_reason.is_none() && foreground_is_fullscreen() {
                let cls = foreground_classname().unwrap_or_default();
                reset_reason = Some(format!("前台全屏窗口（类名 {}）", cls));
            }
            if reset_reason.is_none() {
                if let Some(idx) = xinput_changed(&mut xinput_base) {
                    reset_reason = Some(format!("手柄 {} 有输入", idx));
                }
            }
            if let Some(reason) = reset_reason {
                clean_since = Instant::now();
                println!("[gate] 重置空闲计时: {}", reason);
            }
            if clean_since.elapsed() >= Duration::from_millis(45_000) && idle >= 45_000 {
                let cls = foreground_classname().unwrap_or_else(|| "<无前台>".into());
                let fs = foreground_is_fullscreen();
                println!(
                    "[gate] 四项条件连续满足 45 秒，通过门控（放行时前台类名={}，全屏={})",
                    cls, fs
                );
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}
