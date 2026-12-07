; dsh-launcher-rs 安装脚本（Inno Setup 6）
; 编译：ISCC.exe installer\dsh-launcher-rs.iss

#define AppVersion "1.0.0"
#define AppName "dsh-launcher-rs"
#define AppPublisher "ZhouJunquanaaa"
#define AppUrl "https://github.com/ZhouJunquanaaa/dsh-launcher-rs"

[Setup]
AppId={{9F6C3E18-4D2A-4B9E-8C71-3E5A2F8D1042}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}
AppUpdatesURL={#AppUrl}
VersionInfoVersion={#AppVersion}
DefaultDirName={code:GetDefaultDir}
DisableDirPage=no
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputDir=Output
OutputBaseFilename=dsh-launcher-rs-setup-{#AppVersion}
SetupIconFile=..\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\icon.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式(&D)"; GroupDescription: "附加快捷方式:"

[Files]
Source: "..\target\release\dsh-launcher-rs.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\src-tauri\icons\icon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\dsh-launcher-rs.exe"; IconFilename: "{app}\icon.ico"; WorkingDir: "{app}"; AppUserModelID: "ZhouJunquanaaa.DshLauncherRs"
Name: "{group}\卸载 {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\dsh-launcher-rs.exe"; IconFilename: "{app}\icon.ico"; WorkingDir: "{app}"; Tasks: desktopicon; AppUserModelID: "ZhouJunquanaaa.DshLauncherRs"

[Run]
; 通过 explorer.exe 启动，避免子进程继承 Inno Setup 6.4+ 的 ProcessRedirectionTrustPolicy (RedirectionGuard) 导致 Node.js 访问 NTFS Junction 报错
Filename: "{win}\explorer.exe"; Parameters: """{app}\dsh-launcher-rs.exe"""; Description: "立即启动 {#AppName}"; Flags: nowait postinstall skipifsilent

[Registry]
Root: HKCU; Subkey: "Software\dsh-launcher-rs"; ValueType: string; ValueName: "DataDir"; ValueData: "{code:GetDataDir}"; Flags: uninsdeletevalue

[Code]
var
  DataDirPage: TInputDirWizardPage;
  LastAutoDataDir: String;
  DataDirOverride: String;

function ResolveDataDir(): String;
begin
  if DataDirOverride <> '' then
    Result := DataDirOverride
  else
    Result := DataDirPage.Values[0];
end;

function GetDefaultDir(Param: String): String;
begin
  { 默认安装到 D 盘以节省 C 盘空间；若无 D 盘则回退到用户程序目录 }
  if DirExists('D:\') then
    Result := 'D:\Apps\dsh-launcher-rs'
  else
    Result := ExpandConstant('{autopf}\dsh-launcher-rs');
end;

procedure InitializeWizard;
var
  SavedDataDir: String;
begin
  DataDirPage := CreateInputDirPage(wpSelectDir,
    '选择数据与 dsh 版本存放目录',
    '已下载的 dsh 版本、实例配置和运行日志存放在哪里？',
    '默认直接放在程序安装目录下的 data 文件夹（versions\ 也在其中），不占用 C 盘空间；也可以自定义到任意磁盘目录。',
    False, '');
  DataDirPage.Add('数据与版本目录：');
  DataDirPage.Values[0] := '';
  LastAutoDataDir := '';

  if DataDirOverride <> '' then
  begin
    DataDirPage.Values[0] := DataDirOverride;
    LastAutoDataDir := DataDirOverride;
  end
  else if RegQueryStringValue(HKCU, 'Software\dsh-launcher-rs', 'DataDir', SavedDataDir) and (SavedDataDir <> '') then
  begin
    DataDirPage.Values[0] := SavedDataDir;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  ProposedDataDir: String;
begin
  Result := True;
  { 用户未手动改过数据目录时，自动跟随用户选择的程序安装目录 }
  if (CurPageID = wpSelectDir) and (DataDirOverride = '') then
  begin
    ProposedDataDir := AddBackslash(WizardForm.DirEdit.Text) + 'data';
    if (DataDirPage.Values[0] = '') or (CompareText(DataDirPage.Values[0], LastAutoDataDir) = 0) then
    begin
      DataDirPage.Values[0] := ProposedDataDir;
      LastAutoDataDir := ProposedDataDir;
    end;
  end;
end;

function GetDataDir(Param: String): String;
begin
  Result := ResolveDataDir();
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  DataDir: String;
begin
  if CurStep = ssPostInstall then
  begin
    DataDir := ResolveDataDir();
    if DataDir <> '' then
    begin
      ForceDirectories(DataDir);
      ForceDirectories(AddBackslash(DataDir) + 'versions');
      SaveStringToFile(ExpandConstant('{app}\data-dir.txt'), DataDir, False);
    end;
  end;
end;

function ReadDataDir(): String;
begin
  Result := '';
  if not RegQueryStringValue(HKCU, 'Software\dsh-launcher-rs', 'DataDir', Result) then
    Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ReadDataDir();
    if (DataDir <> '') and DirExists(DataDir) then
    begin
      if MsgBox('是否同时删除数据与 dsh 版本目录？' + #13#10 + DataDir + #13#10 + #13#10 +
                '里面包含已下载的 dsh 版本、实例配置和日志。' + #13#10 +
                '选「否」会保留数据，方便以后重装继续使用。',
                mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(DataDir, True, True, True);
    end;
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\dsh-launcher-rs');
  end;
end;

function InitializeSetup(): Boolean;
begin
  DataDirOverride := ExpandConstant('{param:DATADIR|}');
  Result := True;
end;
