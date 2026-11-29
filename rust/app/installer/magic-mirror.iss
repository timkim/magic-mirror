; Magic Mirror for Windows: Inno Setup script (https://jrsoftware.org/isinfo.php).
; CI builds it after `cargo build --release --workspace`:
;   ISCC.exe /DVersion=0.2.0 rust\app\installer\magic-mirror.iss
; Installs for the current user (no admin prompt), adds a Start menu entry, optionally opens
; .vox files, and includes prism.exe for render farm workers.

#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{51F20055-9319-42BE-BDBE-9DFD214D5805}
AppName=Magic Mirror
AppVersion={#Version}
AppVerName=Magic Mirror {#Version}
AppPublisher=Tim Kim
AppPublisherURL=https://github.com/timkim/magic-mirror
AppUpdatesURL=https://github.com/timkim/magic-mirror/releases
DefaultDirName={autopf}\Magic Mirror
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\..\target\installer
OutputBaseFilename=MagicMirror-Setup-{#Version}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\magic-mirror.exe
UninstallDisplayName=Magic Mirror
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: "vox"; Description: "Open .vox files with Magic Mirror (double-click)"; GroupDescription: "File types:"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\magic-mirror.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\prism.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Magic Mirror"; Filename: "{app}\magic-mirror.exe"
Name: "{autodesktop}\Magic Mirror"; Filename: "{app}\magic-mirror.exe"; Tasks: desktopicon

[Registry]
; .vox opens in Magic Mirror, and it's listed under "Open with" either way.
Root: HKA; Subkey: "Software\Classes\.vox"; ValueType: string; ValueName: ""; ValueData: "MagicMirror.vox"; Flags: uninsdeletevalue; Tasks: vox
Root: HKA; Subkey: "Software\Classes\.vox\OpenWithProgids"; ValueType: string; ValueName: "MagicMirror.vox"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\MagicMirror.vox"; ValueType: string; ValueName: ""; ValueData: "MagicaVoxel scene"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\MagicMirror.vox\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\magic-mirror.exe,0"
Root: HKA; Subkey: "Software\Classes\MagicMirror.vox\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\magic-mirror.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\magic-mirror.exe\SupportedTypes"; ValueType: string; ValueName: ".vox"; ValueData: ""; Flags: uninsdeletekey

[Run]
Filename: "{app}\magic-mirror.exe"; Description: "{cm:LaunchProgram,Magic Mirror}"; Flags: nowait postinstall skipifsilent
