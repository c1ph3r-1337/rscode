#ifndef Mode
  #define Mode "user"
#endif
#ifndef Version
  #define Version "0.2.1"
#endif

[Setup]
AppId={{7E82D7A4-65F1-4B3C-9A0E-1337C1PH3R01}
AppName=RSCode
AppVersion={#Version}
AppPublisher=RSCode
AppPublisherURL=https://github.com/c1ph3r-1337/rscode
AppSupportURL=https://github.com/c1ph3r-1337/rscode/issues
#if Mode == "system"
PrivilegesRequired=admin
DefaultDirName={autopf}\RSCode
OutputBaseFilename=rscode-{#Version}-windows-x64-system-setup
#else
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\RSCode
OutputBaseFilename=rscode-{#Version}-windows-x64-user-setup
#endif
DefaultGroupName=RSCode
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\..\dist\rscode.ico
UninstallDisplayIcon={app}\rscode.exe
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add RSCode to PATH"; GroupDescription: "System integration:"

[Files]
Source: "..\..\target\release\rscode.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\rscode-logo.png"; DestDir: "{app}\assets"; Flags: ignoreversion

[Icons]
Name: "{group}\RSCode"; Filename: "{app}\rscode.exe"
Name: "{autodesktop}\RSCode"; Filename: "{app}\rscode.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\rscode.exe"; Description: "{cm:LaunchProgram,RSCode}"; Flags: nowait postinstall skipifsilent

[Code]
function NeedsAddPath(Param: string): Boolean;
var
  OrigPath: string;
begin
#if Mode == "system"
  if not RegQueryStringValue(HKEY_LOCAL_MACHINE,
    'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
    'Path', OrigPath) then
#else
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
#endif
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Param) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;
