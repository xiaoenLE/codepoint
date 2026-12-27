#ifndef OutputPrefix
#define OutputPrefix "CodePoint-" + AppVersion
#endif
[Setup]
AppId=CodePointRust
AppName=码点助手 Rust
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
VersionInfoProductVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\CodePointRust
DefaultGroupName=CodePoint Rust
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\CodePoint.exe
OutputDir=..\dist
OutputBaseFilename={#OutputPrefix}-Setup-x64
Compression=lzma2
SolidCompression=yes
RestartApplications=no

[Files]
Source: "{#RustExe}"; DestDir: "{app}"; DestName: "CodePoint.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\码点助手 Rust"; Filename: "{app}\CodePoint.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\CodePoint.exe"; Description: "打开码点助手 Rust"; Flags: postinstall nowait skipifsilent unchecked

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "CodePointRust"; Flags: uninsdeletevalue

