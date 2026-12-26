; Inno Setup script: makes the Windows installer. package.sh passes in Version.
[Setup]
AppId={{C2A7E9D4-51B8-4F36-A0E3-9D7B64F1C825}
AppName=Chartmaker
AppVersion={#Version}
AppPublisher=Andrew Cromar
AppPublisherURL=https://github.com/AndrewCromar/yarg-chartmaker
DefaultDirName={autopf}\Chartmaker
DisableProgramGroupPage=yes
; It was called Bandmaker at first, and shouldn't stay in a folder of that name.
UsePreviousAppDir=no
; For the current user only, so no administrator password is needed.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir=..
OutputDir=dist
OutputBaseFilename=yarg-chartmaker-windows-setup
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\yarg-chartmaker.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[InstallDelete]
Type: filesandordirs; Name: "{autopf}\Bandmaker"
Type: files; Name: "{autoprograms}\Bandmaker.lnk"
Type: files; Name: "{autodesktop}\Bandmaker.lnk"

[Files]
Source: "dist\yarg-chartmaker-windows\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Chartmaker"; Filename: "{app}\yarg-chartmaker.exe"
Name: "{autodesktop}\Chartmaker"; Filename: "{app}\yarg-chartmaker.exe"; Tasks: desktopicon

[UninstallDelete]
; The engine is big and easy to get again. Backups and settings stay.
Type: filesandordirs; Name: "{localappdata}\yarg-chartmaker\engine"
Type: filesandordirs; Name: "{localappdata}\yarg-chartmaker\models"

[Run]
; Also runs after a silent install, which is how the app updates itself.
Filename: "{app}\yarg-chartmaker.exe"; Description: "{cm:LaunchProgram,Chartmaker}"; Flags: nowait postinstall
