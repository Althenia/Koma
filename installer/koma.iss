#ifndef MyAppVersion
  #error Build with scripts/windows.ps1
#endif
#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "Koma-Setup-" + MyAppVersion + "-x64"
#endif

[Setup]
#if Ver >= EncodeVer(7, 0, 0)
SetupArchitecture=x64
#endif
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
SetupIconFile={#MyRepoDir}\apps\desktop\assets\brand\koma.ico
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
UninstallDisplayName=Koma {#MyAppVersion} (x64)
UninstallDisplayIcon={app}\Koma.exe
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoTextVersion={#MyAppVersion}.0
VersionInfoCompany=Althenia
VersionInfoDescription=Koma Windows x64 Installer ({#MyAppCommit})
VersionInfoProductName=Koma
VersionInfoProductVersion={#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[InstallDelete]
Type: files; Name: "{app}\koma-desktop.exe"; Check: IsPreviousInstallation

[Files]
Source: "{#MySourceDir}\Koma.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MySourceDir}\login\*"; DestDir: "{app}\login"; Flags: ignoreversion
Source: "{#MySourceDir}\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\Koma"; Filename: "{app}\Koma.exe"
Name: "{group}\Uninstall Koma"; Filename: "{uninstallexe}"

[Registry]
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Version"; ValueData: "{#MyAppVersion}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Commit"; ValueData: "{#MyAppCommit}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "Architecture"; ValueData: "x86_64-pc-windows-msvc"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Althenia\Koma"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey

Root: HKA; Subkey: "Software\Classes\koma-gallery"; ValueType: string; ValueData: "URL:Koma gallery"; Flags: uninsdeletekey; Check: OwnGalleryLinks
Root: HKA; Subkey: "Software\Classes\koma-gallery"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Check: OwnGalleryLinks
Root: HKA; Subkey: "Software\Classes\koma-gallery\DefaultIcon"; ValueType: string; ValueData: """{app}\Koma.exe"",0"; Check: OwnGalleryLinks
Root: HKA; Subkey: "Software\Classes\koma-gallery\shell\open\command"; ValueType: string; ValueData: """{app}\Koma.exe"" --open-shared ""%1"""; Check: OwnGalleryLinks

[Run]
Filename: "{app}\Koma.exe"; Description: "Launch Koma"; Flags: nowait postinstall skipifsilent

[Code]
var
  LinksChecked, RegisterLinks: Boolean;

function OwnGalleryLinks(): Boolean;
var
  Current: String;
begin
  if not LinksChecked then begin
    RegisterLinks := not RegKeyExists(HKA, 'Software\Classes\koma-gallery') or
      (RegQueryStringValue(HKA, 'Software\Classes\koma-gallery\shell\open\command', '', Current) and
      (CompareText(Current, ExpandConstant('"{app}\Koma.exe" --open-shared "%1"')) = 0));
    LinksChecked := True;
  end;
  Result := RegisterLinks;
end;

function IsPreviousInstallation(): Boolean;
var
  PreviousDir: String;
begin
  Result := RegQueryStringValue(HKA, 'Software\Althenia\Koma', 'InstallDir', PreviousDir) and
    (CompareText(RemoveBackslashUnlessRoot(PreviousDir), ExpandConstant('{app}')) = 0);
end;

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

function HasRuntime(RootKey: Integer; Path: String): Boolean;
var
  Ver: String;
begin
  Result := RegQueryStringValue(RootKey, Path, 'pv', Ver) and (Ver <> '') and (Ver <> '0.0.0.0');
end;

function IsWebView2Installed(): Boolean;
begin
  Result :=
    HasRuntime(HKLM32, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}') or
    HasRuntime(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}');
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
      'Microsoft Edge WebView2 Runtime was not detected. Koma will install, but sign-in and private provider pages require WebView2 Runtime: https://go.microsoft.com/fwlink/p/?LinkId=2124703',
      mbInformation, MB_OK, IDOK);
  end;
end;
