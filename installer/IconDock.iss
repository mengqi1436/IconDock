; IconDock 安装包脚本（Inno Setup 6）。
; 本地编译：iscc /DAppVersion=1.2.3 installer\IconDock.iss
; 版本号由 CI 从根 Cargo.toml 读出来用 /DAppVersion 传进来。不能读 exe 的版本信息：Rust 编出的 exe 默认不带版本信息段，会读到空值。
#ifndef AppVersion
  ; 忘了传版本号就写 0.0.0，看文件名一眼能发现
  #define AppVersion "0.0.0"
#endif

#define MyAppName "IconDock"
#define MyAppExe "IconDock.exe"

; 打包的源程序默认取 target\release\IconDock.exe，可用 /DExeSource="路径" 指定别的文件。
#ifndef ExeSource
  #define ExeSource AddBackslash(SourcePath) + "..\target\release\" + MyAppExe
#endif

; 中文语言文件优先用仓库自带的（CI 机器上的 Inno 不带中文翻译），没有再找编译器目录里的。
#if FileExists(SourcePath + "\ChineseSimplified.isl")
  ; 仓库自带的文件用绝对路径（不带 compiler: 前缀），编译器目录里的才加前缀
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
; 这个 AppId 定了就不能再改，改了 Windows 会把它当成另一个软件
AppId={{8A0F5E42-6D3B-4C1E-9A77-52B0D3F1C8A9}
AppName={#MyAppName}
AppVersion={#AppVersion}
UninstallDisplayName={#MyAppName}
AppPublisher=mengqi1436
AppPublisherURL=https://github.com/mengqi1436/IconDock
AppSupportURL=https://github.com/mengqi1436/IconDock/issues
AppUpdatesURL=https://github.com/mengqi1436/IconDock/releases
AppComments=Windows 桌面图标收纳面板
VersionInfoCompany=mengqi1436
VersionInfoDescription=IconDock 安装程序
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#AppVersion}
VersionInfoCopyright=Copyright (C) 2026 mengqi1436
; 最低支持 Windows 10 22H2
MinVersion=10.0.19045
; 许可说明放在首页底部，不单独占一页；许可全文也会装进安装目录（见 [Files]）。
; 只给当前用户安装，不弹管理员权限请求。
PrivilegesRequired=lowest
; 只装 x64 电脑（x64os 不含 ARM64，也不含 ARM 芯片上的模拟环境；换 x64compatible 才会放行模拟环境）。
; 两个指令必须一起设成 x64os，安装器才会按 64 位运行、{sys} 指向真正的 System32。
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
; 默认目录交给下面的 PickDefaultDir 函数挑（优先非系统盘，规则见该函数上方）。
DefaultDirName={code:PickDefaultDir}
; 首页里自己做了目录输入框，不用 Inno 单独的目录页
DisableDirPage=yes
; 升级默认还用上次安装目录，用户在首页改了才按新路径装
UsePreviousAppDir=yes
; 快捷方式直接放进开始菜单，不给选开始菜单文件夹的页
DisableProgramGroupPage=yes
; 不显示"准备安装"页：目录和选项都放在首页了，点安装直接开始
DisableReadyPage=yes
; 卸载器放在安装目录里。Inno 不允许升级时改变这个目录规则，写 {app} 跟旧版展开结果一致。
UninstallFilesDir={app}
; 语言跟着系统走，找不到匹配语言时才弹窗问用户
ShowLanguageDialog=auto
OutputBaseFilename=IconDock-Setup-{#AppVersion}
; 安装界面和安装包都用项目图标（不写这句 Inno 会用自带的默认图标）
SetupIconFile=..\crates\icondock-app\resources\IconDock.ico
UninstallDisplayIcon={app}\IconDock.exe
; 安装包输出到 installer\Output（CI 会用 /O 参数改到独立目录）。
OutputDir=Output

; 亮色皮肤按背景图六档 DPI、品牌图三档 DPI 给全，系统挑最接近的一档，纯色底不带版本号。
; 注意 250% 档图片尺寸必须是 1630x1181 和 551x1055：Inno 6.7.1 官方文档表里写的 1630x1148、534x1022 是错的，
; 照错的尺寸出图会把画面拉高约 3%。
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
; 首页的文字按安装语言从这里取（目录和选项都在首页里）。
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
; 只打包单个 exe；ignoreversion 表示升级时直接覆盖旧文件。
Source: "{#ExeSource}"; DestDir: "{app}"; Flags: ignoreversion
; GPL 协议要求随程序附上许可证全文，装一份到安装目录。
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; 再单独挂一条 dontcopy：安装还没开始时安装目录里没有文件，首页"查看协议"靠它临时解出来打开。
Source: "..\LICENSE"; Flags: dontcopy
; GPL 要求说明去哪拿源码、界面库 Slint 要求保留署名，README 里都写全了，随包附上。
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"; Comment: "Windows 桌面图标收纳面板"
; 卸载快捷方式中英文同名：升级时 Inno 才能直接覆盖旧的那条，不会留下两个卸载入口。
Name: "{autoprograms}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"; \
    Comment: "卸载 IconDock"
; 桌面快捷方式默认不勾，由首页复选框决定（{autodesktop} 就是当前用户的桌面）。
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; \
    WorkingDir: "{app}"; Comment: "Windows 桌面图标收纳面板"; \
    Check: ShouldCreateDesktopIcon

[Registry]
; 开机自启写不写入由 [Code] 的 Check 函数判断，防止升级时把用户在软件里改过的自启开关盖掉。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: string; ValueName: "IconDock"; \
    ValueData: """{app}\{#MyAppExe}"""; Check: ShouldWriteStartupRun
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "IconDock"; Flags: deletevalue; \
    Check: ShouldDeleteStartupRun
; 登记让卸载器卸载时删掉自启项（dontcreatekey + ValueType none 保证安装时自己也不碰这个值）。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "IconDock"; Flags: uninsdeletevalue dontcreatekey

[Run]
; 装完自动把新程序拉起来（静默自动更新也靠这一步拉起新版）；手动安装时用户可以在完成页取消勾选。
Filename: "{app}\{#MyAppExe}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; \
    Flags: nowait postinstall

; 静默升级用：IconDock-Setup-<版本>.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
; 升级时安装器默认会自动关掉正在跑的旧版（Restart Manager 负责），卸载路径则由下面代码处理。

[Code]
// 挑默认安装目录：从 D 盘往后找第一块真正能写的固定硬盘（跳过系统盘、U 盘、光驱、网络盘），
// 返回 <盘>:\Programs\IconDock；试完都不能写就退回当前用户的 %LOCALAPPDATA%\Programs\IconDock。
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
  // 保底目录：优先环境变量，读不到再用 Inno 的 {localappdata}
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

// 卸载顺序：先在 InitializeUninstall 结束进程并调用程序的清理开关（这时候配置文件还在，程序能读设置），
// 等文件全删完后的 usPostUninstall 阶段再按复选框决定删不删数据目录。

var
  // "同时删除配置数据"复选框；静默卸载没有进度窗口，这个值保持 nil
  DeleteDataCheckBox: TNewCheckBox;

// IconDock 平时挂在托盘没有主窗口，卸载直接 taskkill 强杀；桌面图标恢复交给后面的 --uninstall-cleanup 做。
procedure KillIconDockProcess();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'),
    '/f /im "{#MyAppExe}"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // 等半秒让文件句柄和托盘图标释放干净
  Sleep(500);
end;

function InitializeUninstall(): Boolean;
var
  ResultCode: Integer;
begin
  Result := True;
  KillIconDockProcess();
  // 调用程序自带的清理参数恢复桌面图标等（必须在删配置前调，程序要读设置；失败也不拦住卸载）。
  Exec(ExpandConstant('{app}\{#MyAppExe}'), '--uninstall-cleanup',
    ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // 安装器自己再删一遍开机自启注册表项兜底，保证就算程序没跑成也不会留自启残留。
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'IconDock');
end;

procedure InitializeUninstallProgressForm();
begin
  // 静默卸载没有进度窗口，默认保留用户配置数据
  if UninstallSilent() then
    Exit;
  // 在进度条下面加一个"同时删除配置数据"复选框，默认不勾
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
  // 顺手清掉安装器建的上层目录（比如 Programs）：只有空了才删得掉，不会误删同层别的软件。
  RemoveDir(ExtractFileDir(ExpandConstant('{app}')));
  if DeleteDataCheckBox = nil then
    Exit; // 没勾就不动用户数据
  if not DeleteDataCheckBox.Checked then
    Exit;
  // 用户勾选了"删除配置"才把两个数据目录（%APPDATA% 和 %LOCALAPPDATA% 下的 IconDock）删干净
  DelTree(ExpandConstant('{userappdata}\IconDock'), True, True, True);
  DelTree(ExpandConstant('{localappdata}\IconDock'), True, True, True);
end;

// 安装向导的状态存在下面这几个全局变量里：InitializeWizard 填初值，后面的 [Registry]/[Icons] 判断函数读取。
var
  gOldDir: String;
  // 首页两个选项的当前值；静默安装不建控件，用默认值（自启开、桌面图标不开）
  gStartupChecked: Boolean;
  gDesktopChecked: Boolean;
  // 首页自启选项的初始勾选：用来判断用户在首页有没有改过主意
  gInitialStartupChecked: Boolean;
  // 首页上自己建的控件；静默安装不创建，全是 nil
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

// 判断 Path 是不是 Parent 本身或它里面的子目录（按目录边界算，不把 IconDock2 当成 IconDock 的子目录）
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

// 装完拉起新版本前先等旧实例把单实例锁放掉（最多等 15 秒，不放就强杀兜底）：
// 旧锁没放新程序一启动就以为已有实例在跑、自己退出，用户会以为"更新完软件没了"。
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
    // $00100000 是 SYNCHRONIZE 权限常量；锁已经没了时 OpenMutexW 返回 0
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

// 把向导自带的边框线、右上角小图和左下角标签藏起来；静默安装没有窗口，必须先跳过。
procedure ApplySkin();
begin
  if WizardSilent() then
    Exit;
  WizardForm.Bevel.Visible := False;
  WizardForm.Bevel1.Visible := False;
  WizardForm.BeveledLabel.Visible := False;
  WizardForm.WizardSmallBitmapImage.Visible := False;
end;

// 安装时把进度条改细一点，只调高度不动位置。
procedure ApplyPageSkin(CurPageID: Integer);
begin
  if WizardSilent() then
    Exit;
  if CurPageID = wpInstalling then
    WizardForm.ProgressGauge.Height := ScaleY(3);
end;

// 首页上放目录、自启、桌面图标和协议四块：坐标跟着 WelcomeLabel2 的位置往下排（不写死像素，换皮肤也不容易错位）。

procedure DirChangeClick(Sender: TObject);
begin
  DirPathLabel.Visible := False;
  DirChangeButton.Visible := False;
  DirEditBox.Visible := True;
  DirBrowseButton.Visible := True;
end;

procedure DirBrowseClick(Sender: TObject);
var
  Chosen: String;
begin
  if BrowseForFolder(ExpandConstant('{cm:ChooseDirTitle}'), Chosen, False) then
    DirEditBox.Text := Chosen;
end;

// 点"查看协议"：把 [Files] 里 dontcopy 的那份 LICENSE 解到临时目录再打开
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

  // 不指定字体的话中文容易回退成宋体，统一用微软雅黑（电脑里没有系统会自动换）
  DirPathLabel.Font.Name := 'Microsoft YaHei UI';
  LicenseLabel.Font.Name := 'Microsoft YaHei UI';
  StartupCheckBox.Font.Name := 'Microsoft YaHei UI';
  DesktopCheckBox.Font.Name := 'Microsoft YaHei UI';
end;

procedure InitializeWizard;
begin
  // 先拿 Inno 记住的上次安装目录，拿不到再直接查卸载注册表项里的记录兜底。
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

  // 升级时自启默认勾选状态以真实的注册表为准（用户可能在软件里改过）；全新安装默认勾自启、不勾桌面图标。
  gInitialStartupChecked := True;
  if gOldDir <> '' then
    gInitialStartupChecked := RegValueExists(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Run', '{#MyAppName}');
  gStartupChecked := gInitialStartupChecked;
  gDesktopChecked := False;

  // 目录页被隐藏时 Inno 不一定替我们填路径，这里手动把旧目录填上。
  if (gOldDir <> '') and (not WizardSilent()) then
    WizardForm.DirEdit.Text := gOldDir;

  // 静默安装没有界面，皮肤和首页控件都不要建
  if not WizardSilent() then
  begin
    ApplySkin();
    BuildWelcomePage();
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  // 每次切页都要重设一遍外观，因为 Inno 切页时会把控件状态改回默认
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
  // 注意：静默安装也会进到这里，而且返回 False 会直接取消安装而不是跳过这页，
  // 所以静默安装直接放行，目录检查只在手动安装界面里做。
  if WizardSilent() then
    Exit;

  // 把首页里改过但没写回的值同步给安装器（展开过目录编辑框就写回 DirEdit，两个勾选写进全局变量）。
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

  // 不许把软件装进它自己的数据目录里：卸载时勾了"同时删除配置数据"会把整个数据目录删掉，软件也跟着没了。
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

  // 所选目录必须能写：没有就建出来再写个测试文件试试，失败就提示并留在首页。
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
    RemoveDir(Dir); // 只删这次刚建出来、又已经清空的目录
end;

// 升级换了目录？旧目录存在且与新 {app} 不同（不区分大小写、忽略末尾反斜杠）。
function UpgradeChangedDir: Boolean;
begin
  Result := (gOldDir <> '') and (not IsSamePath(gOldDir, ExpandConstant('{app}')));
end;

// 什么时候写开机自启：新装或升级换了目录时按首页勾选写；同一个目录手动升级时，只有用户在首页刚把开关改成开才写。
// 这样升级不会悄悄盖掉用户在软件设置里改过的自启状态。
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

// 什么时候删开机自启：跟上面的写入规则反过来（新装或换目录没勾就删，同目录只有刚被取消勾选才删）。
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

// 只有首页勾了"创建桌面快捷方式"才建（静默安装用默认值 False，不建桌面图标）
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
    // 升级换了目录时 Inno 只关新目录里的程序，不会关旧目录里还在跑的 IconDock，得先手动关掉才删得掉旧文件。
    if UpgradeChangedDir() then
      KillIconDockProcess();
  end
  else if CurStep = ssPostInstall then
  begin
    // 马上拉起新版前，先确保旧实例的单实例锁已经放开
    if not WaitForOldInstanceToExit() then
      KillIconDockProcess();
    if UpgradeChangedDir() then
    begin
      // 新版已经装好，把旧目录里的程序、说明、许可和卸载器文件删掉。
      DeleteFile(gOldDir + '\{#MyAppExe}');
      DeleteFile(gOldDir + '\LICENSE');
      DeleteFile(gOldDir + '\README.md');
      for I := 0 to 9 do
      begin
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.exe');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.dat');
        DeleteFile(gOldDir + '\unins' + Pad3(I) + '.msg');
      end;
      // 只有旧目录空了才删文件夹，里面还有用户自己的东西就留着。
      RemoveDir(gOldDir);
      // 没勾桌面图标且目录换了：原来指向旧目录的桌面快捷方式删掉，免得点了打不开。
      if not gDesktopChecked then
        DeleteFile(ExpandConstant('{autodesktop}\{#MyAppName}.lnk'));
    end;
  end;
end;
