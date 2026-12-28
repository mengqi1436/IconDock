//! IconDock 的核心逻辑：数据模型、存储、应用库规则、搜索、排序、布局操作。
//!
//! 这个 crate 不依赖界面，也不调用 Windows API。需要系统功能的地方都通过
//! [`platform::Platform`] 这个契约，契约的内存假实现在 [`fake`]。
//!
//! # 模块怎么配合
//!
//! 界面层的"应用状态"把下面这些模块串起来，典型顺序是：
//!
//! 1. 启动时 [`storage::load_settings`] 与 [`storage::load_layout`] 读配置。
//!    文件不存在返回默认值；损坏或版本太新时自动备份为 `.bak` 并恢复默认，
//!    通过 [`storage::LoadOutcome::Recovered`] 告诉调用方给用户提示。
//! 2. 后台线程调用 [`platform::Platform::scan_library`] 扫描应用库，
//!    得到 [`platform::ScannedTarget`] 列表；文件存在性与快捷方式解析
//!    也走 [`platform::Platform`]。
//! 3. [`library::build_library_view`] 把扫描结果与布局合并成"应用库视图"，
//!    过滤规则（卸载、帮助、许可证等关键词）与失效判定都在这个模块；
//!    "添加"窗口的类型与开关筛选用 [`library::filter_items`]。
//! 4. 用户的所有整理动作走 [`layout_ops`]：分页与条目的增删移排序、
//!    目标显示设置（一处改、全部分页生效）、应用库隐藏、失效条目的重新定位、
//!    [`layout_ops::prune_orphans`] 清理孤儿。导出导入（[`layout_ops::export_json`] /
//!    [`layout_ops::import_bundle`]，导入按目标标识匹配本机应用库）已实现但还没接进界面。
//! 5. 改完用 [`storage::save_layout`] 与 [`storage::save_settings`] 原子写回；
//!    保存布局前用 [`model::Settings::sync_panel`] 把设置里的面板项同步进去。
//! 6. 面板打字搜索在界面层组合（app 侧 `search_ui::search_with_limit`）：
//!    [`search::NameIndex`] 负责规范化、英文缩写、拼音与多音字白名单匹配，
//!    [`ordering::sort_pinned_first`] 负责"已加入分页的在前"；
//!    纯名称排序用 [`ordering::sort_by_name`]。
//! 7. [`model`] 是所有数据的家：布局（[`model::Layout`]）、设置
//!    （[`model::Settings`]）与短 ID 生成（[`model::IdGenerator`]）。
//!
//! 单元测试与界面层并行开发用 [`fake::FakePlatform`] 安排平台场景，
//! 不需要真的 Windows。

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
