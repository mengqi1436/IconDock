; IconDock 安装脚本 —— Inno Setup 6（DESIGN.md 9.1 安装包 / 9.2 卸载）。
;
; 编译（在仓库根目录）：
;   iscc /DAppVersion=1.2.3 installer\IconDock.iss
; 输出目录可用 /O<路径> 覆盖（见下方 OutputDir 注释）。
;
; 版本号来源（不手抄）：CI 从根 Cargo.toml 的 [workspace.package] version 提取，
; 经预处理器命令行选项 /DAppVersion=<x.y.z> 传入（等价 #define public AppVersion，
; ISPP 文档：iscc -D<name>[=<value>]）。不读 exe 的版本资源：Rust 产物默认没有
; 版本信息段，GetVersionNumbersString 会拿到空值，所以不采用。
#ifndef AppVersion
  ; 兜底：本地直接编译但忘了传 /D 时，文件名会带 0.0.0，一眼能看出来。
  #define AppVersion "0.0.0"
#endif

#define MyAppName "IconDock"
#define MyAppExe "IconDock.exe"

; 唯一的源文件：仓库的 target\release\IconDock.exe。
; SourcePath 是 ISPP 预定义变量（根脚本所在目录，即 installer\）。
; 允许覆盖：iscc /DExeSource="D:\其他路径\IconDock.exe"
#ifndef ExeSource
  #define ExeSource AddBackslash(SourcePath) + "..\target\release\" + MyAppExe
#endif

; 中文语言文件位置（按优先级探测）：
; 1. 仓库自带 installer\ChineseSimplified.isl（issrc 6.7.1 官方收编版，与 CI 镜像
;    预装的 Inno Setup 6.7.1 同版本）：镜像预装的编译器不带中文翻译，随仓库分发
;    才能保证任何环境都能编译；
; 2. 编译器目录 Languages\Unofficial\ChineseSimplified.isl（Inno Setup 6.3+ 本地装了
;    非官方翻译时）；
; 3. 编译器目录 Languages\ChineseSimplified.isl（Inno Setup 7 起升格为官方翻译）。
#if FileExists(SourcePath + "\ChineseSimplified.isl")
  ; 仓库自带的文件用绝对路径，MessagesFile 不带 compiler: 前缀
  #define ChineseIsl AddBackslash(SourcePath) + "ChineseSimplified.isl"
  #define ChineseIslPrefix ""
#elif FileExists(CompilerPath + "Languages\Unofficial\ChineseSimplified.isl")
  #define ChineseIsl "Languages\Unofficial\ChineseSimplified.isl"
  #define ChineseIslPrefix "compiler:"
#else
  #define ChineseIsl "Languages\ChineseSimplified.isl"
  #define ChineseIslPrefix "compiler:"
#endif

[Setup]
; AppId 已固定为此 GUID，正式发布后不得再变（变了会被当成另一个程序）
AppId={{8A0F5E42-6D3B-4C1E-9A77-52B0D3F1C8A9}
AppName={#MyAppName}
AppVersion={#AppVersion}
; 控制面板"卸载程序"里显示的名字
UninstallDisplayName={#MyAppName}
; 安装向导第一页显示 GPL-3.0 许可协议全文（仓库根目录 LICENSE，相对本脚本目录）；
; 静默安装时该页自动跳过并视为同意
LicenseFile=..\LICENSE
; 用户级安装：不请求管理员权限（DESIGN.md 9.1）
PrivilegesRequired=lowest
; 只发 x64，不支持 ARM64（DESIGN.md 第 1、2 节）。x64os 只匹配 x64 Windows，不含 ARM64
; Windows 11 上的 x64 模拟（官方帮助 ArchitecturesAllowed 条：x64compatible 才会放行
; 模拟环境，留作将来放开 ARM64 时改用的值）。两个指令设成同一个值，安装器才会以
; 64 位模式运行，{sys} 指向真正的 System32
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
; 固定安装到当前用户的程序目录（{localappdata} 在 lowest 模式下是
; %LOCALAPPDATA%，常量文档："The path to the current user's local
; (non-roaming) Application Data folder"）
DefaultDirName={localappdata}\Programs\{#MyAppName}
; 目录固定，不给用户选目录的页
DisableDirPage=yes
; 不建开始菜单文件夹（只在 {autoprograms} 下放一个快捷方式），也不给选文件夹的页
DisableProgramGroupPage=yes
; 卸载器 unins*.exe 也放在安装目录（默认值就是 {app}，显式写出以示意图）；
; 按 UninstallFilesDir 文档要求，新版本不得改这个值
UninstallFilesDir={localappdata}\Programs\{#MyAppName}
; 语言选择跟随系统，只在找不到匹配语言时才弹选择框（文档：auto = 只在
; Setup 找不到语言标识匹配时显示对话框）
ShowLanguageDialog=auto
; 升级覆盖正在运行的旧版时：交互式安装会在 Preparing to Install 页询问后经
; Windows Restart Manager 关闭并重启它；静默安装则直接自动关闭（默认 yes）。
; 卸载时的进程处理在下方 [Code] InitializeUninstall 里做（Restart Manager
; 不管卸载路径）。
OutputBaseFilename=IconDock-Setup-{#AppVersion}
; 安装程序、安装向导与卸载器都用项目图标（不写 SetupIconFile 时 Inno Setup 用内置默认图标）
SetupIconFile=..\crates\icondock-app\resources\IconDock.ico
; 控制面板「应用和功能」的卸载条目显示程序图标，不交给 Windows 自选
UninstallDisplayIcon={app}\IconDock.exe
; 编译产物目录：相对 SourcePath（installer\）的 installer\Output。CI 编译时用
; /O<绝对路径> 覆盖到独立目录。
OutputDir=Output

[Languages]
Name: "chinesesimplified"; MessagesFile: "{#ChineseIslPrefix}{#ChineseIsl}"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
; 唯一产物：单个 exe（+crt-static，无 VC 运行库依赖）。
; ignoreversion：Inno 文档对程序自身文件的建议标志，升级时无条件覆盖。
Source: "{#ExeSource}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; 开始菜单一个快捷方式（lowest 模式下 {autoprograms} = 当前用户的
; Programs 目录）。刻意不写 {autodesktop}：不建桌面快捷方式。
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"

[Run]
; 装完自动启动，静默安装也一样（自动更新靠它：客户端静默运行安装包后退出，
; 新版本由这里拉起）。开机自启不由安装包写：程序首次启动时自己写 HKCU Run
; （DESIGN.md 9.1）。
Filename: "{app}\{#MyAppExe}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; \
    Flags: nowait postinstall

; 静默参数（setupcmdline 文档确认全部可用且无冲突设置）：
;   IconDock-Setup-<版本>.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
; /SUPPRESSMSGBOXES 只与 /SILENT、/VERYSILENT 组合生效（文档原文）。
; 升级覆盖正在运行的旧版时（CloseApplications 默认 yes）：交互式安装会在
; Preparing to Install 页询问；静默安装直接自动关闭（2026-12-28 起客户端
; 的自动更新就是静默安装，靠这一条完成升级）。

[Code]
// ============ 卸载（DESIGN.md 9.2）============
// 时序（官方事件文档）：InitializeUninstall -> 进度窗创建（InitializeUninstall-
// ProgressForm）-> 删除文件 -> usPostUninstall -> usDone。
// 我们在 InitializeUninstall 里结束进程并调用程序的清理开关；在 usPostUninstall
// （所有文件已删、进程已退）按复选框状态删配置数据。

var
  // 卸载进度窗上的"同时删除配置数据"复选框；静默卸载不创建（保持 nil）
  DeleteDataCheckBox: TNewCheckBox;

// IconDock 常驻托盘（无主窗口），卸载前先强杀进程。
// 用 taskkill /f：卸载场景可以接受丢弃运行状态；桌面图标由下方
// --uninstall-cleanup 恢复，不依赖进程优雅退出。
procedure KillIconDockProcess();
var
  ResultCode: Integer;
begin
  // {sys} = 系统目录；进程不存在时 taskkill 返回非零，属正常，忽略
  Exec(ExpandConstant('{sys}\taskkill.exe'),
    '/f /im "{#MyAppExe}"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // 给句柄与托盘图标的释放留一点时间
  Sleep(500);
end;

function InitializeUninstall(): Boolean;
var
  ResultCode: Integer;
begin
  Result := True;
  KillIconDockProcess();
  // 调用程序自带的卸载清理开关 --uninstall-cleanup（在 IconDock 的入口里实现；
  // 安装包只负责调用，而且必须赶在删掉配置之前调用，因为程序要读设置）：
  //   1) 删除开机自启的 HKCU Run 注册表值（安装包不写它，程序首次启动时写的）；
  //   2) 设置里开着"隐藏桌面图标"、且桌面图标确实藏着时，恢复显示。
  // 退出码不检查：清理失败不阻断卸载
  // （Exec 文档：返回 False / ResultCode 非零时由调用方决定如何处理）。
  Exec(ExpandConstant('{app}\{#MyAppExe}'), '--uninstall-cleanup',
    ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure InitializeUninstallProgressForm();
begin
  // 静默卸载（/VERYSILENT）不显示进度窗（uninstcmdline 文档），
  // 复选框无从交互：保持 nil，配置数据默认保留（DESIGN.md 9.2）
  if UninstallSilent() then
    Exit;
  // 在进度窗的进度条下加一个"同时删除配置数据"复选框
  // （TUninstallProgressForm 的 ProgressBar/StatusLabel 属性见官方类文档）
  DeleteDataCheckBox := TNewCheckBox.Create(UninstallProgressForm);
  DeleteDataCheckBox.Parent := UninstallProgressForm;
  DeleteDataCheckBox.Left := UninstallProgressForm.StatusLabel.Left;
  DeleteDataCheckBox.Top := UninstallProgressForm.ProgressBar.Top +
    UninstallProgressForm.ProgressBar.Height + ScaleY(12);
  DeleteDataCheckBox.Width := UninstallProgressForm.ProgressBar.Width;
  DeleteDataCheckBox.Caption := '同时删除配置数据（设置、图标库与图标缓存）';
  DeleteDataCheckBox.Checked := False;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  if DeleteDataCheckBox = nil then
    Exit; // 静默卸载：保留配置
  if not DeleteDataCheckBox.Checked then
    Exit;
  // 此时进程已退出、程序文件已删，两个数据目录不再被占用（DESIGN.md 9.2：
  // 默认保留配置，勾选后删 %APPDATA%\IconDock 与 %LOCALAPPDATA%\IconDock）
  DelTree(ExpandConstant('{userappdata}\IconDock'), True, True, True);
  DelTree(ExpandConstant('{localappdata}\IconDock'), True, True, True);
end;
