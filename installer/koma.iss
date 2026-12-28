#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef MyAppCommit
  #define MyAppCommit "unknown"
#endif
#ifndef MySourceDir
  #define MySourceDir "..\target\x86_64-pc-windows-msvc\release"
#endif
#ifndef MyRepoDir
  #define MyRepoDir ".."
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\target"
#endif
#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "Koma-Setup-" + MyAppVersion + "-x64"
#endif

[Setup]
AppId={{8F6C2B41-3E7A-4D9E-9A51-7B2C4D8E1F03}
AppName=Koma
AppVersion={#MyAppVersion}
AppVerName=Koma {#MyAppVersion}
AppPublisher=Althenia
AppPublisherURL=https://github.com/Althenia/Koma
AppSupportURL=https://github.com/Althenia/Koma
DefaultDirName={autopf}\Koma
DefaultGroupName=Koma
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
UninstallDisplayName=Koma {#MyAppVersion} (x64)
UninstallDisplayIcon={app}\koma-desktop.exe
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoCompany=Althenia
VersionInfoDescription=Koma Windows x64 Installer ({#MyAppCommit})
VersionInfoProductName=Koma
VersionInfoProductVersion={#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#MySourceDir}\koma-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MySourceDir}\login\*"; DestDir: "{app}\login"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#MyRepoDir}\docs\GPUI-LICENSE"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "{#MyRepoDir}\docs\INSTALL-GUIDE.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "{#MyRepoDir}\docs\LICENSES.md"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\Koma"; Filename: "{app}\koma-desktop.exe"
Name: "{group}\Uninstall Koma"; Filename: "{uninstallexe}"

[Registry]
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Version"; ValueData: "{#MyAppVersion}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Commit"; ValueData: "{#MyAppCommit}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Architecture"; ValueData: "x86_64-pc-windows-msvc"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\koma-desktop.exe"; Description: "Launch Koma"; Flags: nowait postinstall skipifsilent

[Code]
function ParsePart(var S: String): Integer;
var
  P: Integer;
  Part: String;
begin
  P := Pos('.', S);
  if P > 0 then begin
    Part := Copy(S, 1, P - 1);
    Delete(S, 1, P);
  end else begin
    Part := S;
    S := '';
  end;
  Result := StrToIntDef(Part, 0);
end;

function CompareSemVer(A, B: String): Integer;
var
  I, VA, VB: Integer;
begin
  for I := 1 to 3 do begin
    VA := ParsePart(A);
    VB := ParsePart(B);
    if VA < VB then begin
      Result := -1;
      Exit;
    end;
    if VA > VB then begin
      Result := 1;
      Exit;
    end;
  end;
  Result := 0;
end;

function IsWebView2Installed(): Boolean;
var
  Ver: String;
begin
  Result :=
    RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver) or
    RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver) or
    RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Ver);
  if Result then
    Result := (Ver <> '') and (Ver <> '0.0.0.0');
end;

function InitializeSetup(): Boolean;
var
  ExistingVer: String;
begin
  Result := True;
  if RegQueryStringValue(HKA, 'Software\Althenia\Koma', 'Version', ExistingVer) then begin
    if CompareSemVer(ExistingVer, '{#MyAppVersion}') > 0 then begin
      SuppressibleMsgBox(
        'A newer version of Koma (' + ExistingVer + ') is already installed. Downgrading to {#MyAppVersion} is blocked to protect your library data.',
        mbError, MB_OK, IDOK);
      Result := False;
      Exit;
    end;
  end;
  if not IsWebView2Installed() then begin
    SuppressibleMsgBox(
      'Microsoft Edge WebView2 Runtime was not detected. Koma will install, but in-app provider sign-in requires WebView2 Runtime: https://go.microsoft.com/fwlink/p/?LinkId=2124703',
      mbInformation, MB_OK, IDOK);
  end;
end;
