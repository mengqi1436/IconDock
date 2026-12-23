//! IconDock 的核心逻辑：数据模型、存储、应用库规则、搜索、排序、布局操作。
//!
//! 这个 crate 不依赖界面，也不调用 Windows API。需要系统功能的地方都通过
//! [`platform::Platform`] 这个契约，契约的内存假实现在 [`fake`]。

pub mod fake;
pub mod model;
pub mod platform;
