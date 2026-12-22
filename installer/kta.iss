; Kta Windows installer (Inno Setup), built by .github/workflows/windows.yml.
; Keep MyAppVersion in step with Cargo.toml.

#define MyAppName "Kta"
#define MyAppExeName "kta.exe"
#define MyAppVersion "0.1.0"

[Setup]
AppId={{8E4B1C92-3D6A-4F57-9B2E-71C4A05D9E36}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher=Kta
DefaultDirName={localappdata}\Programs\Kta
DefaultGroupName=Kta
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=Output
OutputBaseFilename=kta-setup
SetupIconFile=..\assets\kta.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\itax-transform.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent
