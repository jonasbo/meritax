; Built by the Windows workflow: ISCC /DAppVersion=0.1.0 installer\meritax.iss
[Setup]
AppId={{7B0B5A52-3C0C-4E0C-9C2F-5D1C2A6E8F41}
AppName=meritax
AppVersion={#AppVersion}
AppPublisher=meritax
DefaultDirName={autopf}\meritax
DisableProgramGroupPage=yes
; Per user, so no administrator rights are needed.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=meritax-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\meritax.exe

[Languages]
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"

[Files]
Source: "..\target\release\meritax.exe"; DestDir: "{app}"; Flags: ignoreversion

; The database in %LOCALAPPDATA%\meritax is never touched, also not when uninstalling.
[Icons]
Name: "{autoprograms}\meritax"; Filename: "{app}\meritax.exe"

[Run]
Filename: "{app}\meritax.exe"; Description: "{cm:LaunchProgram,meritax}"; Flags: nowait postinstall skipifsilent
