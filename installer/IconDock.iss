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
; 「应用和功能」里的发布者与跳转链接（纯注册表显示信息，不影响安装逻辑）
AppPublisher=mengqi1436
AppPublisherURL=https://github.com/mengqi1436/IconDock
AppSupportURL=https://github.com/mengqi1436/IconDock/issues
AppUpdatesURL=https://github.com/mengqi1436/IconDock/releases
AppComments=Windows 桌面图标收纳面板
; 安装包 exe 右键"详细信息"里的版本资源（Inno 只自动填名称与版本，其余留空）
VersionInfoCompany=mengqi1436
VersionInfoDescription=IconDock 安装程序
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#AppVersion}
VersionInfoCopyright=Copyright (C) 2026 mengqi1436
; 最低系统版本：Windows 10 22H2（DESIGN.md 第 2 章把更早的版本列为非目标）
MinVersion=10.0.19045
; 许可协议不单独成页：首页底部给"查看许可协议"入口（[Code] 把 LICENSE 解到临时目录
; 后用系统默认程序打开），GPL-3.0 全文同时随程序装到 {app}\LICENSE（见 [Files]）。
; 静默安装没有向导界面，天然视为同意。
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
; 目录选择改到首页（[Code] 在 Welcome 页自建目录行与选项），不再单独成页；
; 升级默认填入上次安装目录（UsePreviousAppDir=yes），首页可改（升级改目录时
; [Code] 会迁移并清理旧目录的安装文件）
DisableDirPage=yes
; 升级（含客户端静默自动更新）默认沿用上次安装目录，不把已装用户迁到新盘；
; 用户在首页改了路径时按新路径安装（默认值就是 yes，显式写出以固定语义）
UsePreviousAppDir=yes
; 不建开始菜单文件夹（只在 {autoprograms} 下放一个快捷方式），也不给选文件夹的页
DisableProgramGroupPage=yes
; 不显示"准备安装"页：首页已经集成了目录与选项，点"立即安装"直接进安装进度
DisableReadyPage=yes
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

; ---- 向导皮肤（亮色 Apple 风格）----
; 图像区尺寸取自 Inno Setup 6.7.1 isetup.xml 的 WizardBackImageFile / WizardImageFile
; 图像区表（默认字体 + WizardSizePercent 120,120 + WizardKeepAspectRatio=yes），
; 唯独 250% 档按实际图像区出图：bg-250.png 是 1630x1181、brand-250.png 是 551x1055，
; 而 6.7.1 文档表里的 1630x1148 与 534x1022 是文档错误（issrc whatsnew.htm：
; "listed the wrong image area size at 250% DPI (wrong since 6.6.0 and 6.7.0,
; respectively). It now lists 551x1055 and 1630x1181"），照文档表出图会被纵向拉伸约 3%。
; 背景图按 100/125/150/175/200/250% 六档给全，品牌图给 100/175/250% 三档，
; Setup 运行时自动挑最接近的一档。
; 视觉：内容区纯白，品牌图区 Apple 浅灰 #F5F5F7 加居中的产品图标与大片留白；
; 背景图只有纯白底，不写版本号（版本由 /DAppVersion 注入）。
; 皮肤不加任何 Win32 调用、不解包临时文件，静默安装路径不受影响。
WizardStyle=modern hidebevels
WizardBackColor=#FFFFFF
WizardBackImageFile=assets\bg-100.png,assets\bg-125.png,assets\bg-150.png,assets\bg-175.png,assets\bg-200.png,assets\bg-250.png
WizardImageFile=assets\brand-100.png,assets\brand-175.png,assets\brand-250.png
WizardImageBackColor=#F5F5F7
WizardSmallImageFile=

[Languages]
Name: "chinesesimplified"; MessagesFile: "{#ChineseIslPrefix}{#ChineseIsl}"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
; 首页自建控件的文案（按安装语言取）。独立的目录页与任务页已取消，目录与选项都
; 由 [Code] 在 Welcome 页创建，所以文案全部走这里。
chinesesimplified.WelcomeTitle=安装 IconDock
chinesesimplified.WelcomeDesc=桌面图标收纳面板，安装后随时一键唤出。
chinesesimplified.InstallTo=安装位置
chinesesimplified.Change=更改…
chinesesimplified.Browse=浏览…
chinesesimplified.InstallNow=立即安装
chinesesimplified.StartupTask=开机自动启动 IconDock
chinesesimplified.DesktopIconTask=创建桌面快捷方式
chinesesimplified.AgreeLicense=安装即表示您同意 IconDock 的 GPL-3.0 许可协议
chinesesimplified.ViewLicense=查看协议
chinesesimplified.ChooseDirTitle=选择安装位置
english.WelcomeTitle=Install IconDock
english.WelcomeDesc=A dock for your desktop icons. Launch it any time after install.
english.InstallTo=Install to
english.Change=Change...
english.Browse=Browse...
english.InstallNow=Install Now
english.StartupTask=Start IconDock when I log in
english.DesktopIconTask=Create a desktop shortcut
english.AgreeLicense=By installing you agree to the IconDock GPL-3.0 License
english.ViewLicense=View License
english.ChooseDirTitle=Choose install location

[Files]
; 唯一产物：单个 exe（+crt-static，无 VC 运行库依赖）。
; ignoreversion：Inno 文档对程序自身文件的建议标志，升级时无条件覆盖。
Source: "{#ExeSource}"; DestDir: "{app}"; Flags: ignoreversion
; GPL-3.0 要求分发二进制时随附许可文本：装一份到安装目录。
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; 同一份许可再挂一条 dontcopy：首页"查看协议"按钮用 ExtractTemporaryFile 取它
; （安装阶段之前 {app}\LICENSE 还不存在）。
Source: "..\LICENSE"; Flags: dontcopy
; GPL-3.0 第 6 条要求非源码分发时交代源码获取途径：README 里有仓库地址、版权人与
; 许可声明，同时带着 Slint 的署名（Slint Royalty-free 2.0 第 2 条），一份顶两条用。
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; 开始菜单一个快捷方式（lowest 模式下 {autoprograms} = 当前用户的 Programs 目录）。
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"; Comment: "Windows 桌面图标收纳面板"
; 开始菜单的卸载入口。中英文共用同一个名字：升级换目录时 Inno 按同名覆盖，不会
; 留下两条指向不同卸载器的 .lnk。
Name: "{autoprograms}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"; \
    Comment: "卸载 IconDock"
; 桌面快捷方式由首页复选框控制（默认不勾），{autodesktop} 在 lowest 模式下
; 是当前用户桌面。
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"; Comment: "Windows 桌面图标收纳面板"; \
    Check: ShouldCreateDesktopIcon

[Registry]
; 开机自启（HKCU\...\Run\IconDock，值为带引号的 "{app}\IconDock.exe"）。
; 是否写入/删除由 [Code] 的 Check 函数按安装类型决定，避免升级覆盖用户在程序里
; 改过的开关：全新安装按首页复选框写；交互式升级路径没变且复选框没改则不动；
; 静默升级同目录不动；升级换了目录则按复选框更新/删除（旧值指向将被清理的旧 exe）。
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
; 开机自启由上方 [Registry] 的 Check 函数与 [Code] 管理（首页复选框决定勾选状态，
; 不再只靠程序首次启动时自己写）。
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
  // 安装器可能创建过父目录（PickDefaultDir 的 <盘>:\Programs）：{app} 已删空，父目录
  // 为空就一并删掉（非空时 RemoveDir 直接失败，不会误删放在同一父目录里的别的程序）。
  // 放在静默卸载的提前 Exit 之前，静默卸载同样清理。
  RemoveDir(ExtractFileDir(ExpandConstant('{app}')));
  if DeleteDataCheckBox = nil then
    Exit; // 静默卸载：保留配置
  if not DeleteDataCheckBox.Checked then
    Exit;
  // 此时进程已退出、程序文件已删，两个数据目录不再被占用（DESIGN.md 9.2：
  // 默认保留配置，勾选后删 %APPDATA%\IconDock 与 %LOCALAPPDATA%\IconDock）
  DelTree(ExpandConstant('{userappdata}\IconDock'), True, True, True);
  DelTree(ExpandConstant('{localappdata}\IconDock'), True, True, True);
end;

// ============ 安装向导：首页集成、目录校验、升级迁移与开机自启 ============
// 全局状态在 InitializeWizard 记录，安装阶段（[Registry]/[Icons] 的 Check 与
// CurStepChanged）读取。独立的目录页与任务页已取消（DisableDirPage=yes、无 [Tasks]），
// 安装位置与两个选项改由 BuildWelcomePage 在 Welcome 页创建。
var
  gOldDir: String;
  // 首页两个复选框的当前值。静默安装不创建控件，取默认值（开机自启勾选、桌面
  // 快捷方式不勾，与旧版 [Tasks] 的默认一致）
  gStartupChecked: Boolean;
  gDesktopChecked: Boolean;
  // 开机自启复选框的初始值：同目录交互式升级时，只有用户从"未勾选"改成"勾选"
  // 才写 Run 值，没改就不动（避免覆盖用户在程序里改过的开关）
  gInitialStartupChecked: Boolean;
  // 首页自建控件；静默安装不创建，保持 nil
  DirPathLabel: TNewStaticText;
  DirChangeButton: TNewButton;
  DirEditBox: TEdit;
  DirBrowseButton: TNewButton;
  StartupCheckBox: TNewCheckBox;
  DesktopCheckBox: TNewCheckBox;
  LicenseButton: TNewButton;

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

// ============ 升级时序：等旧实例退出 ============
// 客户端更新时 spawn 安装包后自己有序退出；安装器装完由 [Run] 拉起新版本。若旧实例
// 的单实例锁（Local\IconDock.SingleInstance）还没释放，新版本启动后
// acquire_single_instance 拿到 None 会直接退出，用户看到"更新完程序没了"。
// 在 [Run] 之前最多等 15 秒，锁还在就 taskkill 兜底。全新安装没有旧实例，
// OpenMutexW 立刻返回 0，不产生等待。
function OpenMutexW(dwDesiredAccess: LongWord; bInheritHandle: Boolean; lpName: String): THandle;
external 'OpenMutexW@kernel32.dll stdcall';

function CloseHandle(hObject: THandle): Boolean;
external 'CloseHandle@kernel32.dll stdcall';

function WaitForOldInstanceToExit: Boolean;
var
  Mutex: THandle;
  Waited: Integer;
begin
  Result := False;
  for Waited := 0 to 150 do
  begin
    // SYNCHRONIZE = $00100000；锁已释放时 OpenMutexW 返回 0
    Mutex := OpenMutexW($00100000, False, 'Local\IconDock.SingleInstance');
    if Mutex = 0 then
    begin
      Result := True;
      Exit;
    end;
    CloseHandle(Mutex);
    Sleep(100);
  end;
end;

// ============ 向导皮肤与首页 ============
// [Setup] 的 WizardStyle=modern hidebevels 已经把两条内置 bevel 隐藏了，这里再显式
// 隐藏一遍（双保险），并收起右上角的小图位与左下角的小标签。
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

// ---- 首页（Welcome 页）：安装位置、开机自启、桌面快捷方式、许可协议 ----
// 独立目录页与任务页已取消，这四项都排在 WelcomeLabel2 的实际位置之下（不写死坐标，
// 主题换布局也不会错位）。控件的 Parent 是 WelcomePage，所以只在首页可见。

// 点"更改…"：收起路径标签与本按钮，展开编辑框与"浏览…"
procedure DirChangeClick(Sender: TObject);
begin
  DirPathLabel.Visible := False;
  DirChangeButton.Visible := False;
  DirEditBox.Visible := True;
  DirBrowseButton.Visible := True;
  DirEditBox.SetFocus();
end;

// 点"浏览…"：选中的目录写回编辑框
procedure DirBrowseClick(Sender: TObject);
var
  Chosen: String;
begin
  if BrowseForFolder(ExpandConstant('{cm:ChooseDirTitle}'), Chosen) then
    DirEditBox.Text := Chosen;
end;

// 点"查看协议"：把随包携带的 LICENSE 解到临时目录，用系统默认程序打开
// （[Files] 里有一条 dontcopy 的 LICENSE，专供向导期取用）
procedure ViewLicenseClick(Sender: TObject);
var
  ResultCode: Integer;
begin
  ExtractTemporaryFile('LICENSE');
  ShellExec('open', ExpandConstant('{tmp}\LICENSE'), '', '', SW_SHOW, ewNoWait, ResultCode);
end;

procedure BuildWelcomePage();
var
  BaseLeft, RowTop, RowGap, RightEdge: Integer;
  LicenseLabel: TNewStaticText;
begin
  WizardForm.WelcomeLabel1.Caption := ExpandConstant('{cm:WelcomeTitle}');
  WizardForm.WelcomeLabel2.Caption := ExpandConstant('{cm:WelcomeDesc}');
  WizardForm.NextButton.Caption := ExpandConstant('{cm:InstallNow}');

  BaseLeft := WizardForm.WelcomeLabel2.Left;
  RowTop := WizardForm.WelcomeLabel2.Top + WizardForm.WelcomeLabel2.Height + ScaleY(20);
  RowGap := ScaleY(26);
  RightEdge := WizardForm.WelcomePage.Width - ScaleX(24);

  // 安装位置：默认显示当前路径与"更改…"，点开后换成编辑框与"浏览…"
  DirPathLabel := TNewStaticText.Create(WizardForm);
  DirPathLabel.Parent := WizardForm.WelcomePage;
  DirPathLabel.Left := BaseLeft;
  DirPathLabel.Top := RowTop;
  DirPathLabel.AutoSize := True;
  DirPathLabel.Caption := ExpandConstant('{cm:InstallTo}') + '：' + WizardDirValue;

  DirChangeButton := TNewButton.Create(WizardForm);
  DirChangeButton.Parent := WizardForm.WelcomePage;
  DirChangeButton.Width := ScaleX(84);
  DirChangeButton.Height := ScaleY(24);
  DirChangeButton.Left := RightEdge - DirChangeButton.Width;
  DirChangeButton.Top := RowTop - ScaleY(2);
  DirChangeButton.Caption := ExpandConstant('{cm:Change}');
  DirChangeButton.OnClick := @DirChangeClick;

  DirEditBox := TEdit.Create(WizardForm);
  DirEditBox.Parent := WizardForm.WelcomePage;
  DirEditBox.Left := BaseLeft;
  DirEditBox.Top := RowTop - ScaleY(2);
  DirEditBox.Height := ScaleY(24);
  DirEditBox.Text := WizardDirValue;
  DirEditBox.Visible := False;

  DirBrowseButton := TNewButton.Create(WizardForm);
  DirBrowseButton.Parent := WizardForm.WelcomePage;
  DirBrowseButton.Width := ScaleX(84);
  DirBrowseButton.Height := ScaleY(24);
  DirBrowseButton.Left := RightEdge - DirBrowseButton.Width;
  DirBrowseButton.Top := RowTop - ScaleY(2);
  DirBrowseButton.Caption := ExpandConstant('{cm:Browse}');
  DirBrowseButton.Visible := False;
  DirBrowseButton.OnClick := @DirBrowseClick;
  DirEditBox.Width := DirBrowseButton.Left - BaseLeft - ScaleX(8);

  // 两个选项：开机自启（默认按初始值）、桌面快捷方式（默认不勾）
  StartupCheckBox := TNewCheckBox.Create(WizardForm);
  StartupCheckBox.Parent := WizardForm.WelcomePage;
  StartupCheckBox.Left := BaseLeft;
  StartupCheckBox.Top := RowTop + RowGap;
  StartupCheckBox.Width := RightEdge - BaseLeft;
  StartupCheckBox.Caption := ExpandConstant('{cm:StartupTask}');
  StartupCheckBox.Checked := gStartupChecked;

  DesktopCheckBox := TNewCheckBox.Create(WizardForm);
  DesktopCheckBox.Parent := WizardForm.WelcomePage;
  DesktopCheckBox.Left := BaseLeft;
  DesktopCheckBox.Top := RowTop + RowGap * 2;
  DesktopCheckBox.Width := RightEdge - BaseLeft;
  DesktopCheckBox.Caption := ExpandConstant('{cm:DesktopIconTask}');
  DesktopCheckBox.Checked := gDesktopChecked;

  // 许可协议：小字说明加"查看协议"按钮（GPL-3.0 全文同时随程序装到 {app}\LICENSE）
  LicenseLabel := TNewStaticText.Create(WizardForm);
  LicenseLabel.Parent := WizardForm.WelcomePage;
  LicenseLabel.Left := BaseLeft;
  LicenseLabel.Top := RowTop + RowGap * 3 + ScaleY(6);
  LicenseLabel.AutoSize := True;
  LicenseLabel.Caption := ExpandConstant('{cm:AgreeLicense}');

  LicenseButton := TNewButton.Create(WizardForm);
  LicenseButton.Parent := WizardForm.WelcomePage;
  LicenseButton.Width := ScaleX(96);
  LicenseButton.Height := ScaleY(24);
  LicenseButton.Left := RightEdge - LicenseButton.Width;
  LicenseButton.Top := RowTop + RowGap * 3 + ScaleY(2);
  LicenseButton.Caption := ExpandConstant('{cm:ViewLicense}');
  LicenseButton.OnClick := @ViewLicenseClick;

  // 中文系统下默认字体回退到宋体，统一指定微软雅黑 UI（系统没有时 VCL 自动回退）
  DirPathLabel.Font.Name := 'Microsoft YaHei UI';
  LicenseLabel.Font.Name := 'Microsoft YaHei UI';
  StartupCheckBox.Font.Name := 'Microsoft YaHei UI';
  DesktopCheckBox.Font.Name := 'Microsoft YaHei UI';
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

  // 开机自启的初始值：升级时以实际 Run 值为准（用户可能在程序里改过开关），
  // 全新安装默认勾选。桌面快捷方式默认不勾（与旧版 [Tasks] 的默认一致）
  gInitialStartupChecked := True;
  if gOldDir <> '' then
    gInitialStartupChecked := RegValueExists(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Run', '{#MyAppName}');
  gStartupChecked := gInitialStartupChecked;
  gDesktopChecked := False;

  // 目录页已禁用：升级时把首页目录填成上次安装目录（UsePreviousAppDir 之外再兜一层，
  // 目录页不显示时 Setup 未必会替我们填）
  if (gOldDir <> '') and (not WizardSilent()) then
    WizardForm.DirEdit.Text := gOldDir;

  // 皮肤与首页控件：静默安装没有向导界面，一行都不该跑
  if not WizardSilent() then
  begin
    ApplySkin();
    BuildWelcomePage();
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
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
  if CurPageID <> wpWelcome then
    Exit;
  // 静默安装同样会模拟点击 Next，且 NextButtonClick 返回 False 会直接中止安装（不是
  // 跳过页面）；静默安装没有首页控件也不应弹中文提示，目录可写性/数据目录校验只在
  // 交互式向导里做。
  if WizardSilent() then
    Exit;

  // 首页控件的状态同步进安装器：展开过目录就把编辑框写回 WizardForm.DirEdit（{app}
  // 由它展开），两个选项写进全局变量（[Registry]/[Icons] 的 Check 读它们）
  if (DirEditBox <> nil) and DirEditBox.Visible then
    WizardForm.DirEdit.Text := DirEditBox.Text;
  if StartupCheckBox <> nil then
    gStartupChecked := StartupCheckBox.Checked;
  if DesktopCheckBox <> nil then
    gDesktopChecked := DesktopCheckBox.Checked;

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

// [Registry] 写 Run 值判定（Selected 来自首页”开机自动启动”复选框）：
//   - 全新安装：勾选则写；
//   - 升级换了目录：按勾选写（静默也写，否则旧值指向将被清理的旧 exe）；
//   - 同目录交互式升级：仅当用户从”未勾选”改成”勾选”才写（没改则不动 Run）；
//   - 同目录静默升级：不写（避免覆盖用户在程序里改过的开关）。
function ShouldWriteStartupRun: Boolean;
var
  Selected: Boolean;
begin
  Selected := gStartupChecked;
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
//   - 同目录交互式升级：仅当用户从”勾选”改成”未勾选”才删；
//   - 同目录静默升级：不删。
function ShouldDeleteStartupRun: Boolean;
var
  Selected: Boolean;
begin
  Selected := gStartupChecked;
  if gOldDir = '' then
    Result := not Selected
  else if UpgradeChangedDir() then
    Result := not Selected
  else if WizardSilent() then
    Result := False
  else
    Result := gInitialStartupChecked and (not Selected);
end;

// [Icons] 桌面快捷方式的 Check：首页"创建桌面快捷方式"复选框勾选才建
// （静默安装不创建控件，gDesktopChecked 取默认值 False，与旧版一致）
function ShouldCreateDesktopIcon: Boolean;
begin
  Result := gDesktopChecked;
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
    // [Run] 马上要拉起新版本：等旧实例的单实例锁释放，否则新版本启动即退出
    if not WaitForOldInstanceToExit() then
      KillIconDockProcess();
    if UpgradeChangedDir() then
    begin
      // 新版已落到新目录，清理旧目录里的安装文件：主程序、随包的许可与说明、
      // 卸载器文件（unins000.* 及 Inno 可能生成的 unins001.* 等）。
      DeleteFile(gOldDir + '\{#MyAppExe}');
      DeleteFile(gOldDir + '\LICENSE');
      DeleteFile(gOldDir + '\README.md');
      for I := 0 to 9 do
      begin
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.exe');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.dat');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.msg');
      end;
      // 旧目录为空才删：RemoveDir 对非空目录失败，保留用户自己的文件。
      RemoveDir(gOldDir);
      // 桌面快捷方式未勾选且路径变了：旧桌面 .lnk 还指向旧目录 exe，删除。
      if not gDesktopChecked then
        DeleteFile(ExpandConstant('{autodesktop}\{#MyAppName}.lnk'));
    end;
  end;
end;
