#ifndef AppVersion
#define AppVersion "0.1.0"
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

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\viewrs"; Filename: "{app}\viewrs.exe"
Name: "{autodesktop}\viewrs"; Filename: "{app}\viewrs.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\viewrs.exe"; Description: "{cm:LaunchProgram,viewrs}"; Flags: nowait postinstall skipifsilent
