#ifndef VERSION
  #define VERSION "0.1.36"
#endif

[Setup]
AppName=Vouy
AppVersion={#VERSION}
AppPublisher=Woozlit
VersionInfoVersion={#VERSION}
VersionInfoCompany=Woozlit
VersionInfoDescription=Vouy Installer
DefaultDirName={autopf}\Vouy
DefaultGroupName=Vouy
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
DisableWelcomePage=yes
WizardStyle=modern
WizardSizePercent=100
OutputDir=..\dist
OutputBaseFilename=VouySetup
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=lowest
UninstallDisplayIcon={app}\Vouy.exe

[Files]
Source: "..\..\LICENSE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\LICENSES\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\assets\licenses\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\target\release\vouy-app.exe"; DestDir: "{app}"; DestName: "Vouy.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Vouy"; Filename: "{app}\Vouy.exe"
Name: "{autodesktop}\Vouy"; Filename: "{app}\Vouy.exe"

[Run]
Filename: "{app}\Vouy.exe"; Description: "Open Vouy"; Flags: nowait postinstall
