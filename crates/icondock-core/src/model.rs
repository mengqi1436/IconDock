//! 数据模型。M0 只定义平台契约要用到的类型，分页、条目、设置等由 M1 补全。
//!
//! 序列化形状以 `docs/DESIGN.md` 6.2 节为准。

use serde::{Deserialize, Serialize};

/// 条目指向的目标。四类可以启动的目标加系统工具，见方案 4.3 与 4.6。
///
/// 同一个目标可以被多个条目引用，所以重命名、自定义图标、是否提权这些显示设置
/// 存在目标上，在所有分页一致。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Target {
    #[serde(rename = "lnk")]
    Lnk { path: String, display: Display },
    #[serde(rename = "appx")]
    Appx { aumid: String, display: Display },
    #[serde(rename = "file")]
    File { path: String, display: Display },
    #[serde(rename = "folder")]
    Folder { path: String, display: Display },
    #[serde(rename = "url")]
    Url { url: String, display: Display },
    #[serde(rename = "system")]
    System { tool: SystemTool },
}

/// 对目标的显示设置。值为 `None` 的字段表示"用目标本身的默认值"。
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Display {
    pub name: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub run_as_admin: bool,
    pub args: Option<String>,
    pub working_dir: Option<String>,
}

/// 系统工具分页里的十五项，见方案 4.6。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemTool {
    ThisPc,
    RecycleBin,
    Settings,
    ControlPanel,
    TaskManager,
    Lock,
    Sleep,
    Shutdown,
    Reboot,
    Logoff,
    Hibernate,
    Run,
    NetworkConnections,
    ShowDesktop,
    EmptyRecycleBin,
}

impl SystemTool {
    /// 全部十五项，顺序与方案 4.6 的表格一致。
    pub const ALL: [SystemTool; 15] = [
        SystemTool::ThisPc,
        SystemTool::RecycleBin,
        SystemTool::Settings,
        SystemTool::ControlPanel,
        SystemTool::TaskManager,
        SystemTool::Lock,
        SystemTool::Sleep,
        SystemTool::Shutdown,
        SystemTool::Reboot,
        SystemTool::Logoff,
        SystemTool::Hibernate,
        SystemTool::Run,
        SystemTool::NetworkConnections,
        SystemTool::ShowDesktop,
        SystemTool::EmptyRecycleBin,
    ];
}
