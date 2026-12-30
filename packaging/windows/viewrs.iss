#ifndef AppVersion
#define AppVersion "0.4.0"
#endif
#ifndef BinaryPath
#define BinaryPath "..\..\target\release\viewrs.exe"
#endif
#ifndef OutputDir
#define OutputDir "..\..\target\package"
#endif

[Setup]
AppId={{c4aab532-78e5-46f0-85fd-bc45fa23a9c6}
AppName=viewrs
AppVersion={#AppVersion}
AppPublisherURL=https://github.com/xiaosa305/viewrs
AppSupportURL=https://github.com/xiaosa305/viewrs
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
SetupIconFile=viewrs.ico
UninstallDisplayIcon={app}\viewrs.exe,0
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\viewrs
DefaultGroupName=viewrs
LicenseFile=..\..\LICENSE
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
OutputDir={#OutputDir}
OutputBaseFilename=viewrs-{#AppVersion}-windows-x64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
Name: "contextmenu"; Description: "{code:ContextMenuTask}"

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\viewrs"; Filename: "{app}\viewrs.exe"
Name: "{autodesktop}\viewrs"; Filename: "{app}\viewrs.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\viewrs.Image"; ValueType: string; ValueName: ""; ValueData: "viewrs Image"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\viewrs.Image\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"",0"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\viewrs.Image\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey

Root: HKA; Subkey: "Software\viewrs"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\viewrs\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "viewrs"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\viewrs\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "viewrs Image Viewer"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpg"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpeg"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".png"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".bmp"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tif"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tiff"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ico"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tga"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pnm"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pbm"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pgm"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ppm"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pam"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".qoi"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".gif"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".svg"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".avif"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\viewrs\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jxl"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "viewrs"; ValueData: "Software\viewrs\Capabilities"; Flags: uninsdeletevalue

Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\viewrs.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\viewrs.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\viewrs.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletevalue

Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\viewrs"; ValueType: string; ValueName: ""; ValueData: "{code:ContextMenuLabel}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\viewrs\command"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\viewrs"; Flags: deletekey uninsdeletekey; Tasks: not contextmenu

Root: HKA; Subkey: "Software\Classes\.svg\OpenWithProgids"; ValueType: string; ValueName: "viewrs.Image"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\.svg\OpenWithProgids"; ValueName: "viewrs.Image"; Flags: deletevalue uninsdeletevalue uninsdeletekeyifempty; Tasks: not contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.svg\shell\viewrs"; ValueType: string; ValueName: ""; ValueData: "{code:ContextMenuLabel}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.svg\shell\viewrs\command"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.svg\shell\viewrs"; Flags: deletekey uninsdeletekey; Tasks: not contextmenu

Root: HKA; Subkey: "Software\Classes\.avif\OpenWithProgids"; ValueType: string; ValueName: "viewrs.Image"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\.avif\OpenWithProgids"; ValueName: "viewrs.Image"; Flags: deletevalue uninsdeletevalue uninsdeletekeyifempty; Tasks: not contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.avif\shell\viewrs"; ValueType: string; ValueName: ""; ValueData: "{code:ContextMenuLabel}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.avif\shell\viewrs\command"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.avif\shell\viewrs"; Flags: deletekey uninsdeletekey; Tasks: not contextmenu

Root: HKA; Subkey: "Software\Classes\.jxl\OpenWithProgids"; ValueType: string; ValueName: "viewrs.Image"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\.jxl\OpenWithProgids"; ValueName: "viewrs.Image"; Flags: deletevalue uninsdeletevalue uninsdeletekeyifempty; Tasks: not contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.jxl\shell\viewrs"; ValueType: string; ValueName: ""; ValueData: "{code:ContextMenuLabel}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.jxl\shell\viewrs\command"; ValueType: string; ValueName: ""; ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.jxl\shell\viewrs"; Flags: deletekey uninsdeletekey; Tasks: not contextmenu

[Run]
Filename: "{app}\viewrs.exe"; Description: "{cm:LaunchProgram,viewrs}"; Flags: nowait postinstall skipifsilent

[Code]
function SimplifiedChinese: Boolean;
var
  Lang: Integer;
begin
  Lang := GetUILanguage;
  Result := (Lang = $0804) or (Lang = $1004);
end;

function ContextMenuTask(Param: String): String;
begin
  if SimplifiedChinese then
    Result := '将“使用 viewrs 打开”添加到图片右键菜单'
  else
    Result := 'Add "Open with viewrs" to the image context menu';
end;

function ContextMenuLabel(Param: String): String;
begin
  if SimplifiedChinese then
    Result := '使用 viewrs 打开'
  else
    Result := 'Open with viewrs';
end;
