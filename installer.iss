; Inno Setup script for Marten. Build: ISCC installer.iss  (after `cargo build --release`
; and placing ffmpeg.exe in .\ffmpeg\ffmpeg.exe)
#define AppVer GetEnv("MARTEN_VERSION")
#if AppVer == ""
  #define AppVer "0.1.0"
#endif

[Setup]
AppId={{3F9A2D71-8C4B-4E6A-A1D5-7B20C9E4F611}
AppName=Marten
AppVersion={#AppVer}
AppPublisher=The Build Shelf
DefaultDirName={autopf}\Marten
DefaultGroupName=Marten
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\marten.exe
OutputDir=installer
OutputBaseFilename=Marten-Setup

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Start Marten when Windows starts"; Flags: unchecked

[Files]
Source: "target\release\marten.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "ffmpeg\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Marten"; Filename: "{app}\marten.exe"
Name: "{group}\Uninstall Marten"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Marten"; Filename: "{app}\marten.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Marten"; ValueData: """{app}\marten.exe"""; Tasks: startup; Flags: uninsdeletevalue

[Run]
Filename: "{app}\marten.exe"; Description: "Launch Marten"; Flags: nowait postinstall skipifsilent
; relaunch after a silent (auto-)update
Filename: "{app}\marten.exe"; Flags: nowait; Check: WizardSilent
