; Inno Setup script: makes the Windows installer. package.sh passes in Version.
[Setup]
AppId={{C2A7E9D4-51B8-4F36-A0E3-9D7B64F1C825}
AppName=Bandmaker
AppVersion={#Version}
AppPublisher=Andrew Cromar
AppPublisherURL=https://github.com/AndrewCromar/yarg-bandmaker
DefaultDirName={autopf}\Bandmaker
DisableProgramGroupPage=yes
; For the current user only, so no administrator password is needed.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir=..
OutputDir=dist
OutputBaseFilename=yarg-bandmaker-windows-setup
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\yarg-bandmaker.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "dist\yarg-bandmaker-windows\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Bandmaker"; Filename: "{app}\yarg-bandmaker.exe"
Name: "{autodesktop}\Bandmaker"; Filename: "{app}\yarg-bandmaker.exe"; Tasks: desktopicon

[UninstallDelete]
; The engine is big and easy to get again. Backups and settings stay.
Type: filesandordirs; Name: "{localappdata}\yarg-bandmaker\engine"
Type: filesandordirs; Name: "{localappdata}\yarg-bandmaker\models"

[Run]
; Also runs after a silent install, which is how the app updates itself.
Filename: "{app}\yarg-bandmaker.exe"; Description: "{cm:LaunchProgram,Bandmaker}"; Flags: nowait postinstall
