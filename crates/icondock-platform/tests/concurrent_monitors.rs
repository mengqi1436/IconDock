//! 显示器枚举必须能从多个线程同时调用：契约类型是 `Send + Sync`。
//! 曾经的实现把结果放在全局列表里、三步之间不持锁，并发调用会互相抹掉结果。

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
            assert_eq!(
                result.expect("并发调用时也应枚举到显示器"),
                1,
                "本机只有一块显示器"
            );
        }
    }
}
