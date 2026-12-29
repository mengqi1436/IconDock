//! 验证显示器枚举支持多线程同时调用（结果必须放在各自线程的列表里，不能共用全局状态）。

use std::sync::{Arc, Barrier};

use icondock_core::platform::Platform;
use icondock_platform::RealPlatform;

#[test]
fn monitors_survive_concurrent_callers() {
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                (0..64)
                    .map(|_| RealPlatform.monitors().map(|monitors| monitors.len()))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for handle in handles {
        for result in handle.join().expect("线程不应 panic") {
            assert!(
                result.expect("并发调用时也应枚举到显示器") >= 1,
                "至少要枚举到一块显示器"
            );
        }
    }
}
