; Inno Setup script for Lynx. Build: ISCC installer.iss  (after `cargo build --release`
; and placing ffmpeg.exe in .\ffmpeg\ffmpeg.exe)
#define AppVer GetEnv("LYNX_VERSION")
#if AppVer == ""
  #define AppVer "0.1.0"
#endif

[Setup]
AppId={{B7C41E52-6D3A-4F08-9E17-2A5D8C0F3B94}
AppName=Lynx
AppVersion={#AppVer}
AppPublisher=The Build Shelf
DefaultDirName={autopf}\Lynx
DefaultGroupName=Lynx
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\lynx.exe
OutputDir=installer
OutputBaseFilename=Lynx-Setup

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Start Lynx when Windows starts"; Flags: unchecked

[Files]
Source: "target\release\lynx.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "ffmpeg\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Lynx"; Filename: "{app}\lynx.exe"
Name: "{group}\Uninstall Lynx"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Lynx"; Filename: "{app}\lynx.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Lynx"; ValueData: """{app}\lynx.exe"""; Tasks: startup; Flags: uninsdeletevalue

[Run]
Filename: "{app}\lynx.exe"; Description: "Launch Lynx"; Flags: nowait postinstall skipifsilent
; relaunch after a silent (auto-)update
Filename: "{app}\lynx.exe"; Flags: nowait; Check: WizardSilent
