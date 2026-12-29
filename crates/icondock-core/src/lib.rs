//! IconDock 的核心逻辑：数据模型、配置读写、应用库规则、搜索、排序和布局修改。
//!
//! 这里不碰界面，也不直接调用 Windows API；系统操作统一走 [`platform::Platform`]，
//! 测试用内存假实现 [`fake::FakePlatform`] 代替真实系统。

pub mod fake;
pub mod layout_ops;
pub mod library;
pub mod model;
pub mod ordering;
pub mod platform;
#[cfg(test)]
mod property_tests;
pub mod search;
pub mod storage;
