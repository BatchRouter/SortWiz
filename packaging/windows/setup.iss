#ifndef Version
  #error Version is required
#endif
#ifndef Architecture
  #error Architecture is required
#endif
#ifndef PackageDir
  #error PackageDir is required
#endif
#ifndef OutputDir
  #error OutputDir is required
#endif
#if Architecture == "arm64"
  #define Allowed "arm64"
#else
  #define Allowed "x64os"
#endif

[Setup]
AppId={{BA5B67AF-371F-43CD-884B-B66877AF9739}
AppName=SortWiz
AppVersion={#Version}
AppPublisher=BatchRouter
AppPublisherURL=https://batchrouter.com
AppSupportURL=https://github.com/BatchRouter/SortWiz/issues
AppUpdatesURL=https://github.com/BatchRouter/SortWiz/releases
DefaultDirName={localappdata}\Programs\SortWiz
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
UninstallDisplayIcon={app}\sortwiz.exe
PrivilegesRequired=lowest
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\..\assets\sortwiz.ico
OutputDir={#OutputDir}
OutputBaseFilename=sortwiz-windows-{#Architecture}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PackageDir}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\SortWiz"; Filename: "{app}\sortwiz.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\sortwiz.exe"; Description: "Open SortWiz"; Flags: nowait postinstall skipifsilent
