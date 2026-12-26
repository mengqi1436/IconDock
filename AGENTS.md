# IconDock 工作区指令

Windows 桌面图标收纳面板（Rust + Slint 1.19）。权威设计文档：`docs/DESIGN.md`（改敏感区域先读）；行为验证探针与报告在 `docs/verification/`。

## 结构与分层

- Cargo workspace 三层 + `xtask`：`icondock-core`（纯逻辑/模型，无 Win32）、`icondock-platform`（全部 Win32 调用）、`icondock-app`（bin，界面与编排，`ui/*.slint`）。
- **依赖方向**：app → platform → core，不得反向；Win32 类型不出 platform（窗口句柄用 `isize` 传）。
- `icondock-platform/src/lib.rs` 是**逐项 re-export**：新增 pub 函数必须手动加进 use 列表，否则调用方 E0425。
- `icondock-app` 是 bin-only crate：测试跑 `cargo test -p icondock-app --bins`，并加 `--skip 生成文档截图`（避免覆盖 docs/screenshots 产物）。
- 网格/标签栏几何常量唯一来源是 `icondock-app/src/app/panel_ui/grid.rs`，`ui/app.slint` 只引用属性（`apply_look` 写入），不另写数值。

## 构建、测试、交付（每次更改完毕后必做）

1. **清理旧版本产物**：删除 `target/tmp` 下的临时脚本与日志（快照目录 `panel-snapshots/`、决策日志 `audit/`、工作流工具目录保留），确认 `dist/` 旧 exe 待换。
2. **构建新版本**：`cargo build --release -p icondock-app`（约 4 分钟）。
3. **同步交付**：`cp target/release/IconDock.exe dist/IconDock.exe`，然后 `icacls "D:\Code\IconDock\dist\IconDock.exe" /setintegritylevel M`（工作区文件继承低完整性标签，不提级则托盘注册失败、写不了用户数据目录）。
4. `dist\IconDock.exe` 被运行实例占用时用后台等待链：先轮询进程退出，再循环重试 cp（句柄释放有竞态，cp 必须放进重试循环）。
5. **用户验收跑 dist**：改完不同步 dist，用户测的就是旧版。

## 测试与推送前三件套

- 测试前置：`TMP`/`TEMP` 指到 `target/tmp`（沙箱不许写系统 TEMP）。
- 推送前本地必须全绿：`cargo clippy --workspace --all-targets -- -D warnings` + `cargo fmt --check` + 测试（2026-12-26 CI 两次红的教训）。
- `scripts/run-check.ps1` 是带键鼠空闲门控的运行验证；`release-manifest.ps1` 是 GitHub Release 清单签名；本地产物打包不用它们。
- 推送前清洗 `docs/verification/` 里的本机路径（用户名、盘符）。
- 拉取 GitHub 文件内容用 `gh api repos/<owner>/<repo>/contents/<path> --jq '.content' | base64 -d`（raw.githubusercontent.com 直链在本机网络间歇 404/裂图）。

## 界面（Slint）易错点

- `%` 不是取模运算符（Parse error），用 `Math.mod(x, y)`；回调参数不支持下划线占位（`edited(_)` 语法错）。
- key-pressed 的 `e.text` 在 Alt/Ctrl/Win 按下时也带字符：字符分支必须过滤 `e.modifiers.alt/control/meta`（Shift 放行给大写），否则单击 Alt 凭空触发搜索。
- Flickable/固定高度的网格行（如设置页工具勾选组）用手算坐标（`Math.mod(i,2)` 选列、`Math.floor(i/2)` 选行），不走布局容器。
- 新增组件/struct 记得加进 `ui/app.slint` 头部的 import 列表。
- 网格格子宽 `CELL_MIN_W=64` 保底：EntryCell 分离 `icon-w`（图标绘制）与 `cell-w`（格子宽），行高与名称区跟 `icon-w`——小图标档标签才截不断。
- 改界面后用内存快照测试出图检查（不弹窗，可模拟按键与鼠标；模拟不了缩放与悬停）；像素断言探针避开彩色控件，气泡/布局尺寸变化后要同步更新探针坐标。

## 平台层（Win32）要点

- 窗口不占任务栏/Alt+Tab 的现行方案：`WM_STYLECHANGING`+`SetWindowSubclass` 样式守卫 + "创建即落位"时序（winit 会按缓存整体重写 EXSTYLE，补写追不上；热区恢复复用存活窗口，不销毁重建）。取证日志 `[守卫]`/`[窗口] 新实体`。
- clippy `manual_dangling_ptr`：指针标记用 `std::ptr::without_provenance_mut(1)`，不许 `1 as *mut c_void`。
- `GetWindowSubclass` 的静态导入在无 manifest 的测试二进制里报 `STATUS_ENTRYPOINT_NOT_FOUND`（SetWindowSubclass/DefSubclassProc 没问题）；守卫幂等标记用 SetPropW/GetPropW。
- 动作类系统工具图标：Remix Icon line 版矢量数据（24×24）写在 common.slint，统一 `Theme.accent`；`SystemTool::ALL` 15 个工具执行层齐全，勾选集在设置 `enabled_tools`（设置页"系统工具"组）。

## 提交

提交信息一律简体中文，格式 `类型(范围): 简述`；仅在用户明确要求时提交/推送。

## 工作流残留

`.zcode/workflow-runs/` 有未完成工作流（dwfrun-28ff5e1b 设置增强），恢复先 GetWorkflowRun；其接线改动已进 main。
