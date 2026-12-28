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
; 默认安装目录由 [Code] 的 PickDefaultDir 在运行时选择（规则见下方 [Code]）：
;   1. 按盘符顺序取第一个可用的非系统固定磁盘，装到 <盘>:\Programs\IconDock；
;      仅接受 GetDriveTypeW 返回 DRIVE_FIXED 的盘，光驱/可移动盘/网络盘跳过，
;      系统盘按 GetEnv('SystemDrive') 排除；无法创建或写入的盘也跳过；
;   2. 没有可用的非系统固定盘（或都不可写）时，回退到当前用户目录
;      {localappdata}\Programs\IconDock（lowest 模式下 {localappdata} 是
;      %LOCALAPPDATA%，即旧版默认目录）。
DefaultDirName={code:PickDefaultDir}
; 首次安装与升级都显示目录选择页：升级默认填入上次安装目录（UsePreviousAppDir=yes），
; 但允许用户改到新目录（升级改目录时 [Code] 会迁移并清理旧目录的安装文件）
DisableDirPage=no
; 升级（含客户端静默自动更新）默认沿用上次安装目录，不把已装用户迁到新盘；
; 用户在目录页改了路径时按新路径安装（默认值就是 yes，显式写出以固定语义）
UsePreviousAppDir=yes
; 不建开始菜单文件夹（只在 {autoprograms} 下放一个快捷方式），也不给选文件夹的页
DisableProgramGroupPage=yes
; 卸载器 unins*.exe 放在安装目录，跟随 {app}（不再固定写 C 盘路径）。
; Inno 要求新版本不得改 UninstallFilesDir 的值：旧版该值展开后就是旧版 {app}
; （{localappdata}\Programs\IconDock），升级沿用旧目录时 {app} 也是旧目录，
; 展开结果不变；只有全新安装到新盘时才随新 {app} 落位。
UninstallFilesDir={app}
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

; ---- 向导皮肤（暗色）----
; 图像区尺寸取自 Inno Setup 6.7.1 isetup.xml 的 WizardBackImageFile / WizardImageFile
; 图像区表（默认字体 + WizardSizePercent 120,120 + WizardKeepAspectRatio=yes），
; 唯独 250% 档按实际图像区出图：bg-250.png 是 1630x1181、brand-250.png 是 551x1055，
; 而 6.7.1 文档表里的 1630x1148 与 534x1022 是文档错误（issrc whatsnew.htm：
; "listed the wrong image area size at 250% DPI (wrong since 6.6.0 and 6.7.0,
; respectively). It now lists 551x1055 and 1630x1181"），照文档表出图会被纵向拉伸约 3%。
; 背景图按 100/125/150/175/200/250% 六档给全，品牌图给 100/175/250% 三档，
; Setup 运行时自动挑最接近的一档。背景图只有底色与两条发丝线
; （对应 dfm 里 Bevel1 的 y=58 与 Bevel 的 y=314），品牌图只在 Welcome 与
; Finished 页左侧出现；图上不写版本号（版本由 /DAppVersion 注入）。
; 皮肤不加任何 Win32 调用、不解包临时文件，静默安装路径不受影响。
WizardStyle=modern dark hidebevels
WizardBackColor=#0E1013
WizardBackImageFile=assets\bg-100.png,assets\bg-125.png,assets\bg-150.png,assets\bg-175.png,assets\bg-200.png,assets\bg-250.png
WizardImageFile=assets\brand-100.png,assets\brand-175.png,assets\brand-250.png
WizardImageBackColor=#0E1013
WizardSmallImageFile=

[Languages]
Name: "chinesesimplified"; MessagesFile: "{#ChineseIslPrefix}{#ChineseIsl}"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
; 任务页文案：desktopicon 用内置 {cm:CreateDesktopIcon}/{cm:AdditionalIcons}，
; startup 用这里的自定义消息（按安装语言选择）
chinesesimplified.StartupTask=开机自动启动 IconDock
chinesesimplified.StartupGroup=启动选项
english.StartupTask=Start IconDock when I log in
english.StartupGroup=Startup options

[Files]
; 唯一产物：单个 exe（+crt-static，无 VC 运行库依赖）。
; ignoreversion：Inno 文档对程序自身文件的建议标志，升级时无条件覆盖。
Source: "{#ExeSource}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; 开始菜单一个快捷方式（lowest 模式下 {autoprograms} = 当前用户的 Programs 目录）。
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"
; 桌面快捷方式由任务页 desktopicon 控制（默认不勾），{autodesktop} 在 lowest 模式下
; 是当前用户桌面。
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"; Tasks: desktopicon

[Tasks]
; 任务页两个任务。desktopicon 默认不勾（与旧版不建桌面快捷方式的行为一致）；
; startup 默认勾选，与程序 Settings.autostart 默认 true 一致。
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; \
    GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "startup"; Description: "{cm:StartupTask}"; \
    GroupDescription: "{cm:StartupGroup}"

[Registry]
; 开机自启（HKCU\...\Run\IconDock，值为带引号的 "{app}\IconDock.exe"）。
; 是否写入/删除由 [Code] 的 Check 函数按安装类型决定，避免升级覆盖用户在程序里
; 改过的开关：全新安装按任务勾选；交互式升级路径没变且任务没改则不动；静默升级
; 同目录不动；升级换了目录则按任务勾选更新/删除（旧值指向将被清理的旧 exe）。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: string; ValueName: "IconDock"; \
    ValueData: """{app}\{#MyAppExe}"""; Check: ShouldWriteStartupRun
; 需要时删除 Run 值（全新安装未勾选、升级换目录未勾选、交互式升级用户取消勾选）
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "IconDock"; Flags: deletevalue; \
    Check: ShouldDeleteStartupRun
; 无条件登记卸载时删除 Run 值（dontcreatekey + ValueType none：安装时不写也不删，
; 只让卸载器记录一项 utRegDeleteValue；实际删除在卸载器清理阶段执行）
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "IconDock"; Flags: uninsdeletevalue dontcreatekey

[Run]
; 装完自动启动，静默安装也一样（自动更新靠它：客户端静默运行安装包后退出，
; 新版本由这里拉起）。交互式安装由完成页的“运行 IconDock”复选框控制（postinstall）。
; 开机自启由上方 [Tasks]/[Registry] 与 [Code] 管理（不再只靠程序首次启动时自己写）。
Filename: "{app}\{#MyAppExe}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; \
    Flags: nowait postinstall

; 静默参数（setupcmdline 文档确认全部可用且无冲突设置）：
;   IconDock-Setup-<版本>.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
; /SUPPRESSMSGBOXES 只与 /SILENT、/VERYSILENT 组合生效（文档原文）。
; 升级覆盖正在运行的旧版时（CloseApplications 默认 yes）：交互式安装会在
; Preparing to Install 页询问；静默安装直接自动关闭（2026-12-28 起客户端
; 的自动更新就是静默安装，靠这一条完成升级）。

[Code]
// ============ 默认安装目录（非系统盘优先）============
// 由 [Setup] DefaultDirName={code:PickDefaultDir} 调用。规则：
//   1. 按盘符 D: 到 Z: 遍历，GetDriveTypeW 返回 DRIVE_FIXED 才算固定磁盘，
//      光驱、可移动盘、网络盘一律跳过；
//   2. 排除系统盘（GetEnv('SystemDrive')，不假设系统盘是 C:）；
//   3. 候选盘上创建 <盘>:\Programs 与 <盘>:\Programs\IconDock，并写入临时探测
//      文件验证可写（无权限/只读/空间满则换下一块盘）；
//   4. 探测通过后清理探测文件与本次新建的空目录（安装阶段会重建），返回
//      <盘>:\Programs\IconDock；所有非系统固定盘都不可用时回退到当前用户目录
//      {localappdata}\Programs\IconDock（与旧版默认目录一致）。
const
  DRIVE_FIXED = 3;

function GetDriveTypeW(RootPath: String): Cardinal;
external 'GetDriveTypeW@kernel32.dll stdcall';

function PickDefaultDir(Param: String): String;
var
  I: Integer;
  Root, ProgramsDir, AppDir, ProbeFile, Fallback, SystemDrive: String;
  CreatedPrograms, CreatedApp: Boolean;
begin
  // 回退目录：与旧版默认值一致；GetEnv 为空时再退回 Inno 的 {localappdata}
  Fallback := GetEnv('LOCALAPPDATA');
  if Fallback = '' then
    Fallback := ExpandConstant('{localappdata}');
  Result := Fallback + '\Programs\{#MyAppName}';
  SystemDrive := UpperCase(GetEnv('SystemDrive'));
  if Length(SystemDrive) > 2 then
    SystemDrive := Copy(SystemDrive, 1, 2);

  for I := Ord('D') to Ord('Z') do
  begin
    Root := Chr(I) + ':\';
    if (Copy(Root, 1, 2) <> SystemDrive) and
       (GetDriveTypeW(Root) = DRIVE_FIXED) then
    begin
      ProgramsDir := Root + 'Programs';
      AppDir := ProgramsDir + '\{#MyAppName}';
      ProbeFile := AppDir + '\.icondock-write-test.tmp';
      CreatedPrograms := False;
      CreatedApp := False;
      try
        if not DirExists(ProgramsDir) then
          CreatedPrograms := CreateDir(ProgramsDir);
        if DirExists(ProgramsDir) then
        begin
          if not DirExists(AppDir) then
            CreatedApp := CreateDir(AppDir);
          if DirExists(AppDir) then
          begin
            if SaveStringToFile(ProbeFile, 'probe', False) then
            begin
              DeleteFile(ProbeFile);
              if CreatedApp then
                RemoveDir(AppDir);
              if CreatedPrograms then
                RemoveDir(ProgramsDir);
              Result := AppDir;
              Exit;
            end;
          end;
        end;
      except
        // 权限不足/只读/介质异常：清理后继续尝试下一块盘
      end;
      if CreatedApp then
        RemoveDir(AppDir);
      if CreatedPrograms then
        RemoveDir(ProgramsDir);
    end;
  end;
end;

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
  //   1) 删除开机自启的 HKCU Run 注册表值（安装包/程序都可能写过）；
  //   2) 设置里开着"隐藏桌面图标"、且桌面图标确实藏着时，恢复显示。
  // 退出码不检查：清理失败不阻断卸载
  // （Exec 文档：返回 False / ResultCode 非零时由调用方决定如何处理）。
  Exec(ExpandConstant('{app}\{#MyAppExe}'), '--uninstall-cleanup',
    ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // 程序自身的 --uninstall-cleanup 会删 Run 值；安装器再兜一层直接删，
  // 保证即便程序没来得及清理（或测试用占位 exe），卸载也不会残留开机自启值。
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'IconDock');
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

// ============ 安装向导：目录校验、升级迁移与开机自启任务 ============
// 全局状态在 InitializeWizard 记录，安装阶段（[Registry] Check / CurStepChanged）读取。
var
  gOldDir: String;
  gInitialStartupChecked: Boolean;
  gInitialTaskCaptured: Boolean;

function NormalizeDir(Dir: String): String;
begin
  Result := RemoveBackslashUnlessRoot(Trim(Dir));
end;

function IsSamePath(A, B: String): Boolean;
begin
  Result := CompareText(NormalizeDir(A), NormalizeDir(B)) = 0;
end;

// Path 等于 Parent 或位于 Parent 之下（不区分大小写；目录边界按反斜杠判断）
function IsSameOrSubDir(Path, Parent: String): Boolean;
var
  P, Q, Prefix: String;
begin
  P := NormalizeDir(Path);
  Q := NormalizeDir(Parent);
  if CompareText(P, Q) = 0 then
  begin
    Result := True;
    Exit;
  end;
  Prefix := Q;
  if Copy(Prefix, Length(Prefix), 1) <> '\' then
    Prefix := Prefix + '\';
  Result := (Length(P) > Length(Prefix)) and
    (CompareText(Copy(P, 1, Length(Prefix)), Prefix) = 0);
end;

function Pad3(N: Integer): String;
begin
  Result := IntToStr(N);
  while Length(Result) < 3 do
    Result := '0' + Result;
end;

// ============ 向导皮肤 ============
// [Setup] 的 WizardStyle=modern dark hidebevels 已经把两条内置 bevel 隐藏了，
// 这里再显式隐藏一遍（双保险），并收起右上角的小图位与左下角的小标签。
// 首行静默守卫：静默安装没有向导界面，皮肤代码一行都不该跑。
procedure ApplySkin();
begin
  if WizardSilent() then
    Exit;
  WizardForm.Bevel.Visible := False;
  WizardForm.Bevel1.Visible := False;
  WizardForm.BeveledLabel.Visible := False;
  WizardForm.WizardSmallBitmapImage.Visible := False;
end;

// 只改一处：安装进度页的进度条压成一条细线（不改 Top/Left/Width）。
procedure ApplyPageSkin(CurPageID: Integer);
begin
  if WizardSilent() then
    Exit;
  if CurPageID = wpInstalling then
    WizardForm.ProgressGauge.Height := ScaleY(3);
end;

procedure InitializeWizard;
begin
  // 旧安装目录：优先取 WizardForm.PrevAppDir（UsePreviousAppDir=yes 时由 Setup 在
  // FindPreviousData 里从卸载注册表项读取）；为空时再直接查卸载项的两个路径值兜底。
  gOldDir := WizardForm.PrevAppDir;
  if gOldDir = '' then
  begin
    if not RegQueryStringValue(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8A0F5E42-6D3B-4C1E-9A77-52B0D3F1C8A9}_is1',
      'Inno Setup: App Path', gOldDir) then
      RegQueryStringValue(HKCU,
        'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8A0F5E42-6D3B-4C1E-9A77-52B0D3F1C8A9}_is1',
        'InstallLocation', gOldDir);
  end;
  gOldDir := NormalizeDir(gOldDir);
  gInitialStartupChecked := True; // 默认勾选（与 Tasks 定义一致）
  gInitialTaskCaptured := False;
  // 皮肤：静默安装不显示向导，ApplySkin 自身也有守卫
  if not WizardSilent() then
    ApplySkin();
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  // 任务复选框在进入 wpSelectTasks 时由 Setup 的 UpdatePage -> UpdateSelectTasksPage
  // 才创建（InitializeWizard 阶段 TasksList 还是空的，WizardIsTaskSelected 读出来恒为
  // False），所以首次到达任务页时记录初始勾选状态——此时用户还没机会改动。
  if (CurPageID = wpSelectTasks) and (not gInitialTaskCaptured) then
  begin
    gInitialStartupChecked := WizardIsTaskSelected('startup');
    gInitialTaskCaptured := True;
  end;
  // 每页都重跑：Setup 切页时会重设控件状态
  if not WizardSilent() then
  begin
    ApplySkin();
    ApplyPageSkin(CurPageID);
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Dir, DataRoaming, DataLocal, ProbeFile: String;
  DirExisted: Boolean;
begin
  Result := True;
  if CurPageID <> wpSelectDir then
    Exit;
  // 静默安装同样会模拟点击 Next，且 NextButtonClick 返回 False 会直接中止安装（不是
  // 跳过页面）；静默安装没有目录页也不应弹中文提示，目录可写性/数据目录校验只在
  // 交互式向导里做。
  if WizardSilent() then
    Exit;

  Dir := NormalizeDir(WizardDirValue);
  if Dir = '' then
  begin
    SuppressibleMsgBox('请选择安装目录。', mbError, MB_OK, IDOK);
    Result := False;
    Exit;
  end;

  // 拒绝数据目录 %APPDATA%\IconDock 与 %LOCALAPPDATA%\IconDock（及其子目录）：
  // 卸载时勾选“同时删除配置数据”会 DelTree 这两个目录，安装目录若在其内会被一并误删。
  DataRoaming := NormalizeDir(ExpandConstant('{userappdata}\{#MyAppName}'));
  DataLocal := NormalizeDir(ExpandConstant('{localappdata}\{#MyAppName}'));
  if IsSameOrSubDir(Dir, DataRoaming) or IsSameOrSubDir(Dir, DataLocal) then
  begin
    SuppressibleMsgBox('不能将 IconDock 安装到数据目录：' + #13#10 + DataRoaming + #13#10 +
      DataLocal + #13#10 + '卸载时勾选“同时删除配置数据”会连同安装目录一起删除，请改选其他目录。',
      mbError, MB_OK, IDOK);
    Result := False;
    Exit;
  end;

  // 所选目录必须可写：不存在则创建（含父目录），再写探测文件；失败给中文提示并留在目录页。
  DirExisted := DirExists(Dir);
  if not DirExisted then
  begin
    if not ForceDirectories(Dir) then
    begin
      SuppressibleMsgBox('无法创建安装目录：' + #13#10 + Dir + #13#10 +
        '请检查路径是否有效，以及当前账户是否有写入权限。', mbError, MB_OK, IDOK);
      Result := False;
      Exit;
    end;
  end;
  ProbeFile := AddBackslash(Dir) + '.icondock-write-test.tmp';
  if not SaveStringToFile(ProbeFile, 'probe', False) then
  begin
    DeleteFile(ProbeFile);
    if not DirExisted then
      RemoveDir(Dir);
    SuppressibleMsgBox('所选安装目录不可写：' + #13#10 + Dir + #13#10 +
      '请选择其他目录，或检查该目录的写入权限。', mbError, MB_OK, IDOK);
    Result := False;
    Exit;
  end;
  DeleteFile(ProbeFile);
  if not DirExisted then
    RemoveDir(Dir); // 仅删除本次探测新建且已恢复为空的目录
end;

// 升级换了目录？旧目录存在且与新 {app} 不同（不区分大小写、忽略末尾反斜杠）。
function UpgradeChangedDir: Boolean;
begin
  Result := (gOldDir <> '') and (not IsSamePath(gOldDir, ExpandConstant('{app}')));
end;

// [Registry] 写 Run 值判定：
//   - 全新安装：startup 勾选则写；
//   - 升级换了目录：按 startup 勾选写（静默也写，否则旧值指向将被清理的旧 exe）；
//   - 同目录交互式升级：仅当用户从“未勾选”改成“勾选”才写（没改则不动 Run）；
//   - 同目录静默升级：不写（避免覆盖用户在程序里改过的开关）。
function ShouldWriteStartupRun: Boolean;
var
  Selected: Boolean;
begin
  Selected := WizardIsTaskSelected('startup');
  if gOldDir = '' then
    Result := Selected
  else if UpgradeChangedDir() then
    Result := Selected
  else if WizardSilent() then
    Result := False
  else
    Result := Selected and (not gInitialStartupChecked);
end;

// [Registry] 删 Run 值判定（与 ShouldWriteStartupRun 同一套分支，取反方向）：
//   - 全新安装：未勾选则删（清理残留）；
//   - 升级换了目录：未勾选则删；
//   - 同目录交互式升级：仅当用户从“勾选”改成“未勾选”才删；
//   - 同目录静默升级：不删。
function ShouldDeleteStartupRun: Boolean;
var
  Selected: Boolean;
begin
  Selected := WizardIsTaskSelected('startup');
  if gOldDir = '' then
    Result := not Selected
  else if UpgradeChangedDir() then
    Result := not Selected
  else if WizardSilent() then
    Result := False
  else
    Result := gInitialStartupChecked and (not Selected);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  I: Integer;
begin
  if CurStep = ssInstall then
  begin
    // 升级换了目录：Restart Manager 只关注本次安装要覆盖的新目录文件，不会关闭
    // 仍从旧目录运行的 IconDock；先用 taskkill 关掉，否则旧目录的 exe 被占用删不掉。
    if UpgradeChangedDir() then
      KillIconDockProcess();
  end
  else if CurStep = ssPostInstall then
  begin
    if UpgradeChangedDir() then
    begin
      // 新版已落到新目录，清理旧目录里的安装文件：主程序 + 卸载器文件
      // （unins000.* 及 Inno 可能生成的 unins001.* 等）。
      DeleteFile(gOldDir + '\{#MyAppExe}');
      for I := 0 to 9 do
      begin
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.exe');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.dat');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.msg');
      end;
      // 旧目录为空才删：RemoveDir 对非空目录失败，保留用户自己的文件。
      RemoveDir(gOldDir);
      // 桌面快捷方式任务未勾选且路径变了：旧桌面 .lnk 还指向旧目录 exe，删除。
      if not WizardIsTaskSelected('desktopicon') then
        DeleteFile(ExpandConstant('{autodesktop}\{#MyAppName}.lnk'));
    end;
  end;
end;
