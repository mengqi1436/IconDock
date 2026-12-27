//! `icondock-platform` 的集成测试：只跑没有副作用的东西。
//!
//! 不测任何会改系统状态或弹窗的操作（启动、系统工具、隐藏桌面图标、开机自启、
//! 取前台与窗口外观），那些由主代理做串行的运行验证。单实例的监听窗口是
//! message-only 的，不可见，可以在测试里创建。

use std::path::Path;

use icondock_core::model::Target;
use icondock_core::platform::{contract_violations, Platform};
use icondock_platform::RealPlatform;

fn platform() -> RealPlatform {
    RealPlatform
}

/// 契约自检：只读方法的全部规定都要满足。
#[test]
fn contract_violations_is_empty() {
    let violations = contract_violations(&platform());
    assert!(violations.is_empty(), "违反契约：{violations:?}");
}

/// 扫描：应用库非空、名称非空，AppsFolder 来源单独统计。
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
    // 不打印名称与路径，只报计数
    println!("AppsFolder 打包应用条目数：{appx}");
}

/// 解析不存在的快捷方式路径返回 NotFound。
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

/// 对记事本取 32 与 64 的图标，宽高与像素长度正确。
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

/// 启动不存在的文件返回错误（带 FLAG_NO_UI，系统不会弹错误对话框）。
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

/// 给不支持的目标（商店应用、网址）提权要返回 Unsupported。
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

    // 全序 + 反对称：两两互比，方向必须相反，相等时两边都 Equal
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

    // 大小写不敏感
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

    // 排序自检：直接排序后应保持顺序
    let mut sorted = pinyin;
    sorted.sort_by(|a, b| p.compare_names(a, b));
    assert_eq!(sorted, pinyin);
}

/// 名称比较是全序的属性测试：自反、反对称、传递。语料覆盖空串、ASCII、中文、混合、
/// 大小写变体，用固定种子（DefaultHasher 派生递增计数）确定性生成，结果可复现。
/// 传递性同时约束主路径（CompareStringEx）与兜底路径（逐字节比较）的整体一致。
#[test]
fn compare_names_total_order_property() {
    use std::cmp::Ordering;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let p = platform();

    // 确定性伪随机：每轮把递增计数喂给 DefaultHasher，种子固定序列固定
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

    // 自反：cmp(a, a) == Equal
    for a in &names {
        assert_eq!(
            p.compare_names(a, a),
            Ordering::Equal,
            "自反失败：{a:?} 与自身比较不是 Equal"
        );
    }

    // 反对称：全部有序对，方向必须互逆
    for a in &names {
        for b in &names {
            assert_eq!(
                p.compare_names(a, b),
                p.compare_names(b, a).reverse(),
                "反对称失败：{a:?} / {b:?}"
            );
        }
    }

    // 传递：抽 20000 个三元组，a<=b 且 b<=c 则 a<=c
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

/// 版本号不小于 19045（本机基线），语言非空，数据目录落在正确的环境变量根下。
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

/// 显示器：至少一块，恰好一块主屏。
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

/// 单实例：第一次调用拿到互斥体；已有实例时第二次调用必须返回 `None`，
/// 并且显示请求要真的送到第一个实例的监听窗口。只创建内核对象和一个不可见的
/// message-only 窗口，没有副作用。本机若已有 IconDock 在运行，跳过全部断言：
/// 判据是监听窗口是否存在（不碰互斥体，低完整性测试进程打不开中完整性实例的互斥体）。
/// 注意常驻工具的机器上几乎总有实例在跑，这条测试在那里不设防，单实例的运行验证
/// 由门控放行后的真实启动覆盖。
#[test]
fn second_instance_signals_the_first_one() {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, FindWindowExW, PeekMessageW, TranslateMessage, HWND_MESSAGE, MSG,
        PM_REMOVE,
    };

    // 已有实例在运行时，断言无从做起，跳过。判据是 message-only 的监听窗口存在；
    // 检查要在自己创建监听窗口之前做，否则查到的是自己的。用户双击启动的那份可能
    // 已提到中完整性，而本测试进程的工作区副本是低完整性，连它的互斥体都打不开，
    // 所以这里只认窗口，不试着碰互斥体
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

    // 消息是投递进队列的，要在创建窗口的线程上泵一下消息才会送达
    let deadline = Instant::now() + Duration::from_secs(3);
    while !fired.load(AtomicOrdering::SeqCst) && Instant::now() < deadline {
        // 安全性：只取出并派发本线程消息队列里的消息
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
