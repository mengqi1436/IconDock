//! 平台层集成测试，只跑不改系统状态、不弹窗的只读或无副作用操作
//! （不测真实启动程序、关机、隐藏桌面图标、改开机自启、抢前台等）。

use std::path::Path;

use icondock_core::model::Target;
use icondock_core::platform::{contract_violations, Platform};
use icondock_platform::RealPlatform;

fn platform() -> RealPlatform {
    RealPlatform
}

#[test]
fn contract_violations_is_empty() {
    let violations = contract_violations(&platform());
    assert!(violations.is_empty(), "违反契约：{violations:?}");
}

#[test]
fn scan_library_returns_entries() {
    let scanned = platform().scan_library().expect("扫描应用库不应失败");
    assert!(!scanned.is_empty(), "应用库不应为空");
    for item in &scanned {
        assert!(!item.name.is_empty(), "扫描条目的名称不应为空");
    }
    let appx = scanned
        .iter()
        .filter(|item| {
            matches!(
                item.source,
                icondock_core::platform::LibrarySource::AppsFolder
            )
        })
        .count();
    println!("AppsFolder 打包应用条目数：{appx}");
}

#[test]
fn shortcut_target_missing_file_is_not_found() {
    let missing = std::env::temp_dir().join("icondock-test-nonexistent.lnk");
    let error = platform()
        .shortcut_target(&missing)
        .expect_err("不存在的快捷方式应当返回错误");
    assert!(
        matches!(error, icondock_core::platform::PlatformError::NotFound(_)),
        "应当是 NotFound，实际是 {error:?}"
    );
}

#[test]
fn icon_notepad_two_sizes() {
    let target = Target::File {
        path: "C:\\Windows\\System32\\notepad.exe".to_owned(),
        display: Default::default(),
    };
    for size in [32u32, 64u32] {
        let icon = platform()
            .icon(&target, size)
            .expect("取图标不应失败")
            .expect("记事本应当有图标");
        assert_eq!(icon.width, size, "宽度应为 {size}");
        assert_eq!(icon.height, size, "高度应为 {size}");
        assert_eq!(
            icon.pixels.len(),
            (size as usize) * (size as usize) * 4,
            "像素缓冲长度应为 宽×高×4"
        );
    }
}

/// 启动不存在的文件只返回错误，不弹系统对话框（代码里带 `SEE_MASK_FLAG_NO_UI`）。
#[test]
fn launch_missing_file_fails() {
    let request = icondock_core::platform::LaunchRequest {
        target: Target::File {
            path: "C:\\icondock-test-nonexistent\\nothing.exe".to_owned(),
            display: Default::default(),
        },
        run_as_admin: false,
        args: None,
        working_dir: None,
    };
    let error = platform()
        .launch(&request)
        .expect_err("启动不存在的文件应当失败");
    assert!(
        matches!(error, icondock_core::platform::PlatformError::System(_)),
        "应当是 System 错误，实际是 {error:?}"
    );
}

#[test]
fn launch_run_as_admin_unsupported_types() {
    let appx = icondock_core::platform::LaunchRequest {
        target: Target::Appx {
            aumid: "IconDock.Test_0000000000000!App".to_owned(),
            display: Default::default(),
        },
        run_as_admin: true,
        args: None,
        working_dir: None,
    };
    let error = platform()
        .launch(&appx)
        .expect_err("商店应用提权应当被拒绝");
    assert!(
        matches!(
            error,
            icondock_core::platform::PlatformError::Unsupported(_)
        ),
        "应当是 Unsupported，实际是 {error:?}"
    );
}

/// 名称比较：全序、反对称、大小写不敏感，并验证拼音序。
#[test]
fn compare_names_is_total_order_and_pinyin() {
    let p = platform();

    let names = ["", "a", "A", "微信", "Visual Studio Code", "7-Zip", "钉钉"];
    for a in names {
        for b in names {
            let forward = p.compare_names(a, b);
            let backward = p.compare_names(b, a);
            assert_eq!(
                forward,
                backward.reverse(),
                "compare_names({a:?}, {b:?}) 不是反对称的"
            );
            if a == b {
                assert_eq!(
                    forward,
                    std::cmp::Ordering::Equal,
                    "相同输入应当相等：{a:?}"
                );
            }
        }
    }

    assert_eq!(p.compare_names("abc", "ABC"), std::cmp::Ordering::Equal);
    assert_eq!(
        p.compare_names("WeChat", "wechat"),
        std::cmp::Ordering::Equal
    );

    // 拼音序：a < ba < ci < de < e < fa
    let pinyin = ["啊", "吧", "次", "的", "俄", "发"];
    for pair in pinyin.windows(2) {
        assert_eq!(
            p.compare_names(pair[0], pair[1]),
            std::cmp::Ordering::Less,
            "拼音序 {} 应在 {} 之前",
            pair[0],
            pair[1]
        );
    }

    let mut sorted = pinyin;
    sorted.sort_by(|a, b| p.compare_names(a, b));
    assert_eq!(sorted, pinyin);
}

/// 随机拼一批名字验证全序性质（自反、反对称、传递）。随机源用固定递增值喂 DefaultHasher，
/// 每次跑出来的样本都一样；传递性同时防止 `CompareStringEx` 和兜底逐字节比较混用时自相矛盾。
#[test]
fn compare_names_total_order_property() {
    use std::cmp::Ordering;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let p = platform();

    let mut hasher = DefaultHasher::new();
    let mut counter = 0u64;
    let mut next = move || {
        counter += 1;
        counter.hash(&mut hasher);
        hasher.finish()
    };

    let fragments = [
        "",
        "a",
        "A",
        "z",
        "7",
        "zip",
        "ZIP",
        "IconDock",
        "icondock",
        "ICONDOCK",
        "微",
        "信",
        "钉钉",
        "微信",
        "WeChat",
        "wechat",
        "Visual Studio",
        "vscode",
        "0",
        "！",
    ];
    let mut names: Vec<String> = vec![
        String::new(),
        "a".to_owned(),
        "微信".to_owned(),
        "Visual Studio Code".to_owned(),
        "7-Zip".to_owned(),
    ];
    while names.len() < 200 {
        let first = fragments[(next() as usize) % fragments.len()];
        let second = fragments[(next() as usize) % fragments.len()];
        let mut name = String::new();
        name.push_str(first);
        name.push_str(second);
        names.push(name);
    }

    for a in &names {
        assert_eq!(
            p.compare_names(a, a),
            Ordering::Equal,
            "自反失败：{a:?} 与自身比较不是 Equal"
        );
    }

    for a in &names {
        for b in &names {
            assert_eq!(
                p.compare_names(a, b),
                p.compare_names(b, a).reverse(),
                "反对称失败：{a:?} / {b:?}"
            );
        }
    }

    for _ in 0..20_000 {
        let a = &names[(next() as usize) % names.len()];
        let b = &names[(next() as usize) % names.len()];
        let c = &names[(next() as usize) % names.len()];
        if p.compare_names(a, b) != Ordering::Greater && p.compare_names(b, c) != Ordering::Greater
        {
            assert_ne!(
                p.compare_names(a, c),
                Ordering::Greater,
                "传递失败：{a:?} <= {b:?} <= {c:?} 但 {a:?} > {c:?}"
            );
        }
    }
}

#[test]
fn system_info_and_data_dirs() {
    let p = platform();
    assert!(
        p.os_build_number() >= 19045,
        "版本号 {} 过小",
        p.os_build_number()
    );
    assert!(!p.system_language().is_empty(), "语言不应为空");
    println!("系统语言：{}", p.system_language());

    let dirs = p.data_dirs().expect("数据目录不应失败");
    let appdata = std::env::var("APPDATA").expect("APPDATA 应当已设置");
    let local = std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA 应当已设置");
    assert!(
        Path::new(&dirs.config).starts_with(&appdata),
        "config 应在 %APPDATA% 下：{:?}",
        dirs.config
    );
    assert!(
        Path::new(&dirs.local).starts_with(&local),
        "local 应在 %LOCALAPPDATA% 下：{:?}",
        dirs.local
    );
    assert!(
        Path::new(&dirs.logs).starts_with(&local),
        "logs 应在 %LOCALAPPDATA% 下：{:?}",
        dirs.logs
    );
    assert_ne!(dirs.config, dirs.local);
    assert_ne!(dirs.local, dirs.logs);
}

#[test]
fn monitors_have_exactly_one_primary() {
    let monitors = platform().monitors().expect("显示器枚举不应失败");
    assert!(!monitors.is_empty(), "至少要有一块显示器");
    assert_eq!(
        monitors.iter().filter(|m| m.is_primary).count(),
        1,
        "恰好要有一块主屏"
    );
    println!("显示器数：{}", monitors.len());
}

/// 单实例测试：没有别的 IconDock 在跑时才完整断言（第二次拿不到互斥体、且能把显示请求发给第一个实例）。
/// 如果机器上已经开着 IconDock（比如中完整性的正式版），直接跳过：低完整性测试进程打不开它的互斥体，
/// 硬测也没法判。
#[test]
fn second_instance_signals_the_first_one() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, FindWindowExW, PeekMessageW, TranslateMessage, HWND_MESSAGE, MSG,
        PM_REMOVE,
    };

    // 必须在创建自己的监听窗口之前查已有实例，否则会查到自己；只查窗口不碰互斥体，避开完整性级别拦截
    let existing = unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            windows::core::w!("IconDockMessageWindow"),
            windows::core::PCWSTR::null(),
        )
    };
    if matches!(existing, Ok(hwnd) if !hwnd.0.is_null()) {
        println!("已有 IconDock 实例在运行，跳过单实例断言");
        return;
    }

    let fired = Arc::new(AtomicBool::new(false));
    let listener = {
        let fired = Arc::clone(&fired);
        icondock_platform::ShowRequestListener::new(Box::new(move || {
            fired.store(true, AtomicOrdering::SeqCst);
        }))
        .expect("创建监听窗口不应失败")
    };
    let first = icondock_platform::acquire_single_instance().expect("创建互斥体不应失败");
    let Some(_guard) = first else {
        println!("已有 IconDock 实例在运行，跳过单实例断言");
        return;
    };

    let second = icondock_platform::acquire_single_instance().expect("第二次调用不应失败");
    assert!(second.is_none(), "已有实例时第二次获取必须返回 None");

    // 消息是投递到队列的，必须在创建窗口的本线程泵消息循环才会触发回调
    let deadline = Instant::now() + Duration::from_secs(3);
    while !fired.load(AtomicOrdering::SeqCst) && Instant::now() < deadline {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        fired.load(AtomicOrdering::SeqCst),
        "第二个实例的显示请求应当送达第一个实例的监听窗口"
    );
    drop(listener);
}
