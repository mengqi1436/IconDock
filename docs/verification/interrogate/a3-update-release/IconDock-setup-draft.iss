; IconDock 安装脚本草稿 —— 依据 DESIGN.md 9.1
; 本机未安装 Inno Setup（where ISCC 与常见路径均未找到），此草稿从未编译，未验证。

#define MyAppName "IconDock"
#define MyAppVersion "1.0.0"
#define MyAppExe "IconDock.exe"

[Setup]
; AppId 必须在正式发布前固定为随机生成的 GUID，不得再变
AppId={{8A0F5E42-6D3B-4C1E-9A77-52B0D3F1C8A9}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
; 用户级安装，不需要管理员权限
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#MyAppName}
; 语言选择跟随系统
ShowLanguageDialog=auto
OutputBaseFilename=IconDock-{#MyAppVersion}-setup
OutputDir=installer-out
; 不需要管理员授权的卸载
UninstallFilesDir={localappdata}\Programs\{#MyAppName}

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
; 唯一产物：单个 exe（+crt-static，无 VC 运行库依赖）
Source: "dist\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; 开始菜单一个快捷方式；不建桌面快捷方式（不写 {autodesktop}）
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"

[Run]
; 装完自动启动；静默安装（/VERYSILENT）时不启动
; 开机自启不由安装包写，由程序首次启动时自行写 HKCU Run（类型 REG_SZ，格式 "完整路径" 参数）
Filename: "{app}\{#MyAppExe}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent

; 静默参数：IconDock-1.0.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
