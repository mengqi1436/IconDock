# IconDock 工作区指令

Windows 桌面图标收纳面板（Rust + Slint 1.19）。权威设计文档：`docs/DESIGN.md`（改敏感区域先读）；行为验证探针与报告在 `docs/verification/`。

## 结构与分层

- Cargo workspace 三层 + `xtask`：`icondock-core`（纯逻辑/模型，无 Win32）、`icondock-platform`（全部 Win32 调用）、`icondock-app`（bin，界面与编排，`ui/*.slint`）。
- **依赖方向**：app → platform → core，不得反向；Win32 类型不出 platform（窗口句柄用 `isize` 传）。
- `icondock-platform/src/lib.rs` 是**逐项 re-export**：新增 pub 函数必须手动加进 use 列表，否则调用方 E0425。
- `icondock-app` 是 bin-only crate：测试跑 `cargo test -p icondock-app --bins -- --skip 生成文档截图`（`--skip` 与过滤词都必须放在 `--` 之后，跳过它是为了不覆盖 docs/screenshots 产物；跑完看结果行里的通过数，别只看退出码）。
- 网格/标签栏几何常量唯一来源是 `icondock-app/src/app/panel_ui/grid.rs`，`ui/app.slint` 只引用属性（`apply_look` 写入），不另写数值。
- 设置弹窗**每个设置一个文件**：`ui/settings/*_setting.slint`（继承行组件 `setting_row.slint`，右侧控件写在实例体里经 `@children` 落位）。`theme_page.slint`、`general.slint` 组合本页设置并转发回调；配色页只有一个设置，外壳 `ui/settings_pop.slint` 直接放。外壳只管标题、分区导航（主题/配色/通用，页码 0–2）与定位，Rust 侧只认外壳这一层。新增设置：新建设置文件 + 在所属页文件登记一个块。系统工具勾选不在设置弹窗里，而在「系统工具」标签（下标 0）的右键菜单：菜单由 Rust `sync_tab_menu_model` 生成（添加/新建分页/分隔线 + 15 个工具项），工具项动作编号 31..=45（`menus::tool_menu_action` 不看 `menu_ctx` 直接分派），`ContextMenu` 的 `keep-open-from`（`tab-menu` 设为 31）让这些项点击只切勾选态、不收菜单；普通标签 tab-menu、entry-menu、blank-menu 仍点一项立即关。
- 配色家族在 `icondock-core/src/model.rs` 分两类：原创四套在 `THEME_TABLE`（各有亮暗两组 15 个 token）；参考站（BairesDev AI Colors）八套在 `SITE_TABLE`（存原站五色、强调色下标、`on-primary`、本色亮暗，token 由 `site_tokens` 派生），**只有本色一组、不随主题三值变**，色卡显示原站五色（`source_colors`）。**原站色值逐字照搬，不许稀释或手调**。加原创家族要同步改枚举、`ALL`、`display_name`、表里两组值；加原站配色要登记 `SITE_TABLE` 并补测试里的 `SITE_COLORS` 钉子。对比度由 `every_family_is_readable_in_both_variants` 锁定（主文字 ≥7、次要文字/强调色/主按钮文字 ≥3.9；青碧强调色豁免到 3.3）。原创色卡的色点在 `panel_ui::build_swatches` 从 token 取（别取亮变体与强调色同值的 `primary_bg`）；强调色块上的勾号与开关圆点用 `Theme.on-primary`，别写死白色。快照里数色块上的勾号/圆点只数色块内部（见 `snapshots.rs` 的 `count_toward_ink`）。
- 手算坐标的网格里（配色页等），子元素要**在实例上显式给 `width`/`height`**：放进 `Rectangle` 的组件若只在内部声明尺寸，会被父容器拉伸盖掉。

## 构建、测试、交付（每次更改完毕后必做）

1. **清理旧版本产物**：删除 `target/tmp` 下的临时脚本与日志（快照目录 `panel-snapshots/`、决策日志 `audit/`、工作流工具目录保留），确认 `dist/` 旧 exe 待换。
2. **构建新版本**：`cargo build --release -p icondock-app`（约 4 分钟）。
3. **同步交付**：`cp target/release/IconDock.exe dist/IconDock.exe`，然后 `icacls "D:\Code\IconDock\dist\IconDock.exe" /setintegritylevel M`（工作区文件继承低完整性标签，不提级则托盘注册失败、写不了用户数据目录）。在 Git Bash 里直接这样调用会失败（退出码 87）：`/setintegritylevel` 会被当成路径做转换，要加 `MSYS_NO_PATHCONV=1` 前缀，或改用 PowerShell 调 `icacls`；提完用 `icacls <文件>` 读回，确认有 `Medium Mandatory Level` 这一行。
4. `dist\IconDock.exe` 被运行实例占用时挂等待链：按进程名总数轮询实例退出（别按进程路径过滤，双击启动的实例路径取不到），cp 放进重试循环（句柄释放有竞态）。等待链必须挂到会话外（`Start-Process`），ZCode 的后台任务约 50 分钟会被环境终止。
5. **用户验收跑 dist**：改完不同步 dist，用户测的就是旧版。

## 测试、发版与环境

- Git Bash 里 `cargo` 默认不在 PATH：先 `export PATH="/c/Users/Sjc/.cargo/bin:$PATH"`。源文件换行为 LF（CRLF 会造成整文件冲突）。
- 测试前置：`TMP`/`TEMP` 指到 `target/tmp`（沙箱不许写系统 TEMP）。中文测试过滤词在 Git Bash 下可能匹配不到，普通过滤词用 ASCII。
- 推送前本地必须全绿：`cargo clippy --workspace --all-targets -- -D warnings` + `cargo fmt --check` + 测试。
- CI 跑在 Windows Server 2022（无 Mica 等 Win11 能力）：行为随系统版本变化的函数，**参数校验排在版本检查前面**。本地复现集成用 `cargo test --workspace --locked --no-fail-fast`（默认写法在首个失败二进制处就停）；模拟旧系统可把版本检查临时改成恒真再跑。
- 发版由推 `v*` 标签触发 `.github/workflows/release.yml`：三个并行 job（`test` 跑 debug 测试并复用 main 的 check 缓存、`build` 用 `cargo build --release -p icondock-app --locked` 出正式 exe 并核对导入表、`publish` 汇总前两者做打包签名发布与清单回写；实测约 5 分半，旧单 job 约 11 分钟）。发版步骤：根 `Cargo.toml` 升版本号 → `cargo update -w` → 提交推送 → 等 main 的 CI 绿 → `git tag -a vX.Y.Z` → `git push origin main vX.Y.Z`。若远端有 bot 回写的清单提交，先 `git pull --rebase` 再推。
- `scripts/run-check.ps1` 是带键鼠空闲门控的运行验证，`release-manifest.ps1` 是清单签名；本地产物打包都不用它们。
- 推送前清洗 `docs/verification/` 里的本机路径（用户名、盘符）。
- 拉取 GitHub 文件内容用 `gh api repos/<owner>/<repo>/contents/<path> --jq '.content' | base64 -d`（raw.githubusercontent.com 直链在本机网络间歇 404/裂图）；删 Release 用 `gh release delete <标签> --yes --cleanup-tag`（连远端标签一起删）。

## 界面（Slint）易错点

- `%` 不是取模运算符（Parse error），用 `Math.mod(x, y)`；回调参数不支持下划线占位（`edited(_)` 语法错）。
- key-pressed 的 `e.text` 在 Alt/Ctrl/Win 按下时也带字符：字符分支必须过滤 `e.modifiers.alt/control/meta`（Shift 放行给大写），否则单击 Alt 凭空触发搜索。
- Flickable/固定高度的网格行（如配色页的色卡网格）用手算坐标（`Math.mod(i,3)` 选列、`Math.floor(i/3)` 选行），不走布局容器。
- 可滚动的 `Flickable` 若视口是手算坐标的 `Rectangle`，**必须在 Flickable 上显式写 `content-height`**（视口 `height` 引用它）：Slint 1.19 自动计算只合并布局类型子元素，不写时 `content-height` 等于自身高度，滚轮与拖动全被丢弃。验证要派发 `WindowEvent::PointerScrolled` 比较前后画面。
- 面板网格与添加窗口列表在 Flickable 旁放常显 `ScrollBar`（`common.slint`，内容超过一屏才画）：滑块画在列表右缘内边距里、不收窄条目；面板那处的 `visible` 写在外层包装容器上（写实例上会盖掉组件内「不足一屏不画」的条件）。
- 新增组件/struct 记得加进 `ui/app.slint` 头部的 import 列表。
- 手算坐标的容器里，高度会变的子元素也要显式写 `y`：只给尺寸的元素会被摆到父元素正中，高度随滚动变化的轨道段就曾因此滑进滑块底下（2026-12-28 滚动条）。
- 网格格子宽 `CELL_MIN_W=64` 保底：EntryCell 分离 `icon-w`（图标绘制）与 `cell-w`（格子宽），行高与名称区跟 `icon-w`——小图标档标签才截不断。
- 改界面后用内存快照测试出图检查（不弹窗，可模拟按键与鼠标；模拟不了缩放与悬停）；像素断言探针避开彩色控件，气泡/布局尺寸变化后要同步更新探针坐标（`pixel_at` 收的是面板坐标，边距由它自己加）。
- 盒式布局里固定高度的控件（开关、芯片、按钮）默认贴交叉轴起点，在行里会偏上：要垂直居中就用一层 `VerticalLayout { alignment: center }` 包住（设置页的 `SettingRow` 把它做成了 `@children` 插槽）。
- 别拿字体字形当图标（勾选框、右键菜单勾选列、添加窗口选中记号曾用 `"✓"`，已全部换成 `Path`）：快照环境不渲染字形，勾号落点无从验证；小图标一律用 `Path` 画。
- 快照必须是确定性的：假图标的颜色按条目在待填清单里的序号决定，清单要按格子位置排序（`fill_icons_with`），不能直接迭代哈希表（迭代顺序每个进程不同，同一份代码两次出图会不一样）。改界面前后各出一次快照，除有意改动的位置外应逐字节相同；新增可见元素时给它加像素断言，并用「临时藏起来确认断言会红」验证断言有效。
- 回调里先收自己的状态，再调会重建 `for` 模型的 Rust 回调（`entry-dropped`、刷新行模型之类），顺序不能反（拖动松手的 `activated` 是样板）。Slint 生成的回调里每条访问根属性的语句都从当前格子经弱引用上溯到根，行模型一重建格子就被释放，上溯失败整条语句被跳过：复位写在后面会留在画面上（指示线）或停在真（`drag-active`，下一次单击被当成拖动放手）。`PopupWindow` 里同理且更狠：菜单行回调若先 `root.close()` 再 `root.picked()`，弹窗一关后一句 `picked` 根本发不出去（实测普通动作全丢）；反过来先 `picked` 再按 `keep-open-from` 判断 `close()`，要求会重建菜单模型的动作落在不收菜单的分支里。快照里用 `PointerPressed`、`PointerMoved`（挪出 6 像素阈值）、`PointerReleased` 能走完整的拖动手势，这类复位只有走手势才测得到，直接调 `entry_drag_move` 加 `entry_drop` 测不到。
- 顶部标签栏横向条带：`Flickable` 鼠标平移超 8 像素会抢走标签事件使拖动排序失效，故条带写 `interactive: false` + `mouse-drag-pan-enabled: false`；滚轮与拖动用 `TouchArea` 自己实现，且滚轮 `TouchArea` 必须声明在标签循环**之前**（否则会吞标签点击）。`content-width` 必须显式写，落点算式不再减 `tab-pad`。条带空白（`tab-pan`）包在 `WindowMoveArea` 里：空白按下拖动=移动窗口、单击=收搜索、滚轮=平移条带、标签拖动=排序并存（契约见 `tab_scroll_tests.rs`）。
- 别让界面元素按「失去焦点」自我销毁（弹出物抢焦点时销毁输入框会导致焦点落空、打字即搜索失效）。搜索栏只在查询词为空时按 Esc 或单击面板空白处收起；空白收回时先把焦点交还给打字处理域（焦点不在输入框里就不动，免得打断重命名）。

## 面板状态（panel_ui）要点

- `panel_ui::dispatch` 持 `borrow_mut`，重入即 panic，发布版直接退出。会被自建窗口的消息同步触达的入口必须用不重入的借用（`try_borrow_mut`，借不到就跳过）：托盘唤出末尾的 `panel_shown` 是内联写法，各窗口的 `on_close_requested` 走 `dispatch_if_free`。两处有意不合并，两条修复各自可回退。文件对话框是在持借用的回调里打开的，它的模态循环会派发本线程的消息：Slint 托盘与单实例监听是自建窗口，窗口过程里同步调回调，会重入；经 winit 的事件（`invoke_from_event_loop`、定时器、窗口关闭请求）在回调执行期间被 winit 缓冲，回调返回后才派发，不会重入。所以 `dispatch_if_free` 只是防御，新入口要不要防重入，看它的消息是否绕过 winit。
- `AddWindow` 组件自己声明了 `callback close-requested`，生成的方法 `add.on_close_requested` 与窗口关闭请求 `add.window().on_close_requested` 同名不同物；挂错了不报编译错，只会悄悄替换前一个。
- 改设置的函数改完要把选中态回写界面属性（主题、配色按 `attach` 同一套算法算规范索引）：芯片的选中态是只读比较，不回写就停在旧选择上。
- 图标提取名额满时请求进 `icon_queue`，到达后 `refill_icons` 补发并丢弃过期档位的键；别改回名额满直接返回占位。
- 行为回归测试放 `*_tests.rs` 子模块，样板（最小布局、假平台显示器）在 `test_support.rs`；先写出失败的复现测试再修，修复后做变异验证。
- 托盘图标是设置项（`tray_icon`，默认开、缺字段按开），`tray::TrayIcon::set_shown` 放下或重建组件。程序常驻靠 `run_event_loop_until_quit`，不靠托盘图标，别改回 `run_event_loop`（它在窗口全关、托盘隐藏时会自己结束）。退出入口有两个：托盘菜单与面板空白处右键菜单的动作 24，编号在 `app.slint` 与 `panel_ui/menus.rs` 各写一遍。测试平台造不出托盘，图标的真实显隐只能真机验证（`tray.rs` 的图标在快照里也画不出来）。
- 「打开所在位置」（动作 6）要选中的路径由 core 的 `library::location_to_reveal` 决定，app 只接线：快捷方式穿透到解析出的目标（定位到应用本体），解析失败、目标为空、目标不存在时退回 `.lnk` 自己；文件与文件夹是自身。解析要碰 COM 与磁盘，放进启动请求所在的那个后台线程，别在 `dispatch` 持借用的界面线程里做（2026-12-28）。行为测试在 `open_location_tests.rs`，靠假平台的 `launches` 记录断言 `/select,` 参数。

## 平台层（Win32）要点

- 窗口不占任务栏/Alt+Tab 的现行方案：`WM_STYLECHANGING`+`SetWindowSubclass` 样式守卫 + "创建即落位"时序（winit 会按缓存整体重写 EXSTYLE，补写追不上；热区恢复复用存活窗口，不销毁重建）。取证日志 `[守卫]`/`[窗口] 新实体`。这类时序问题单测锁不住（快照环境没有 Shell 与事件循环）：改窗口样式、属主、显隐之后必须真机验证任务栏按钮与 Alt+Tab。
- clippy `manual_dangling_ptr`：指针标记用 `std::ptr::without_provenance_mut(1)`，不许 `1 as *mut c_void`。
- 应用库的扫描来源是开始菜单两级（递归收 `.lnk`）、桌面两级（只收顶层 `.lnk`）和 `shell:AppsFolder`；桌面快捷方式与开始菜单指向同一程序时在扫描层去重（开始菜单优先）。扫描主体 `scan_dirs` 的目录与解析器都是参数，测试用临时目录驱动，不在测试里取 known folder。新增来源要同步三处：`LibrarySource`、`scan_dirs`、面板侧的来源计数日志（`summarize_sources`）。
- `IShellLinkW::GetPath` 取快捷方式目标要用默认标志（让 shell 展开环境变量），别用 `SLGP_RAWPATH`：Windows 自带程序的快捷方式目标写成 `%windir%\system32\cmd.exe`、`%comspec%`，原始写法拿去判断存在性永远是不存在，本机 42 条系统程序（命令提示符、PowerShell、任务管理器、各种管理工具）被整批判成失效，在添加窗口里既不显示也搜不到（2026-12-28）。验证 W3 当初数的「43 个失效」就是它，曾当成与本机吻合写进设计文档。失效条目在添加窗口里默认整条隐藏，"某个系统程序搜不到"先查失效判定。测试里用 `SetPath("%ComSpec%")` 加 `IPersistFile::Save` 就能造出目标带环境变量的真实 `.lnk`。
- `GetWindowSubclass` 的静态导入在无 manifest 的测试二进制里报 `STATUS_ENTRYPOINT_NOT_FOUND`（SetWindowSubclass/DefSubclassProc 没问题）；守卫幂等标记用 SetPropW/GetPropW。
- 动作类系统工具图标：Remix Icon line 版矢量数据（24×24）写在 common.slint，统一 `Theme.accent`；`SystemTool::ALL` 15 个工具执行层齐全，勾选集在设置 `enabled_tools`（勾选入口在「系统工具」标签右键菜单）。这个向量的顺序就是系统工具分页里的显示顺序（拖动改它，`Settings::move_tool`），新勾选的排在末尾；标签右键菜单里的勾选列表仍按 `SystemTool::ALL` 排。

## 安装包与自动更新

- 权威说明在 `docs/DESIGN.md` 9.1–9.4。安装脚本 `installer/IconDock.iss`（Inno Setup 6.7.1，UTF-8 带 BOM），版本号由 CI 从根 `Cargo.toml` 提取后经 `/DAppVersion=` 传入；`AppId` GUID 固定不可改。中文语言文件用仓库自带的 `installer/ChineseSimplified.isl`。
- 向导为亮色 Apple 风格，页序只有首页、进度页、完成页：安装目录与「开机自启 / 桌面快捷方式」复选框都在首页自建控件里（`DisableDirPage=yes`、无 `[Tasks]`、`DisableReadyPage=yes`）。自建控件的状态读取与静默安装分支要小心：静默安装不创建控件、会模拟点击 Next，而 `NextButtonClick` 返回 False 会直接中止安装。皮肤背景图 250% 档尺寸按 6.7.1 实际图像区（`bg-250.png` 1630×1181、`brand-250.png` 551×1055），官方文档表里的尺寸是错的。
- **本机未装 ISCC**：安装脚本只有推标签后的 Release CI 会真正编译验证，改 `iss`（尤其 `[Code]` 新增 external 函数、页序、自建控件）后要在真机看一次交互与静默安装。改完同步更新 `docs/DESIGN.md` 9.1。
- **Inno Pascal Script 的类名与方法要照文档写**（2026-12-29 发 v0.0.1 时连踩三次；ISCC 只报第一个错误就停，本机无 ISCC 只能在推标签后由 Release CI 暴露）：标签是 `TNewStaticText`、按钮是 `TNewButton`、复选框是 `TNewCheckBox`、编辑框是 `TEdit`——Delphi 的 `TLabel` / `TButton` 与 `TNewLabel` 在 Inno 里都不存在；不支持 `SetFocus`；`BrowseForFolder` 是三参数 `(Prompt, var Directory, Reserved: Boolean)`。改完 `[Code]` 直接推标签验证最快（编译错误几十秒就暴露，失败就 `git push origin :refs/tags/<标签>` 加 `git tag -d` 重来），不必先等 CI 绿。
- 分发与更新只发安装包（Release 四件套：`IconDock-Setup-<版本>.exe`、`SHA256SUMS`、`latest.json`、`latest.sig`，不发裸 exe）。客户端每 15 分钟读 `main` 分支 `update/latest.json` 的 raw 链接，先验 ed25519 签名（原始字节验签通过才解析）再比版本，下载安装包校验 SHA-256 后以 `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=...` 静默重装并退出，靠安装器关闭旧实例、覆盖安装并拉起新版（安装器在 `[Run]` 前会等单实例锁 `Local\IconDock.SingleInstance` 释放）。Release 成功后 bot 会把 `update/` 两个文件提交回 main（`[skip ci]`）。

## 提交

提交信息一律简体中文，格式 `类型(范围): 简述`（类型：新增/修复/文档/重构/测试/性能/杂项）；仅在用户明确要求时提交/推送。

## 发布说明

**每一次发布都必须在 GitHub Release 里写出详细的更新内容**（`gh release edit <标签> --notes ...`），不能只留 GitHub 自动生成的 Changelog 链接。CI 的 release.yml 只生成四件套（安装包、清单、清单签名、SHA256SUMS），发布说明由人补——**CI 跑完不等于发布完成**。

写给用户看，不照抄提交记录。至少写清：

- 这一版**新增**了什么、**修复**了什么、**重构或优化**了什么；
- 有没有**行为变化**（界面、默认项、升级方式、文件位置）；
- 升级时**要注意什么**（要不要重启、配置会不会丢、旧目录怎么处理）；
- 这一版是**怎么验证的**，以及哪些部分**没有验证**。

同类改动合并成一条写，提交哈希与文件清单不进发布说明。
