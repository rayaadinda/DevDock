#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#ifndef SourceExe
  #define SourceExe "..\target\release\devdock.exe"
#endif

[Setup]
AppId={{B4A8D9E2-6F31-4C7A-9B12-4E8F5D2C7A10}}
AppName=DevDock
AppVersion={#AppVersion}
AppPublisher=DevDock
AppPublisherURL=https://github.com/rayaadinda/DevDock
AppSupportURL=https://github.com/rayaadinda/DevDock/issues
AppUpdatesURL=https://github.com/rayaadinda/DevDock/releases
DefaultDirName={autopf}\DevDock
DefaultGroupName=DevDock
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=DevDock-v{#AppVersion}-windows-x64-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Launch DevDock automatically when Windows starts"; GroupDescription: "Startup options:"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\examples\*"; DestDir: "{app}\examples"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\DevDock"; Filename: "{app}\devdock.exe"
Name: "{autodesktop}\DevDock"; Filename: "{app}\devdock.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "DevDock"; ValueData: """{app}\devdock.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\devdock.exe"; Description: "{cm:LaunchProgram,DevDock}"; Flags: nowait postinstall skipifsilent
