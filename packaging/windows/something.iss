; Inno Setup script for the Windows installer. Built by .github/workflows/release.yml:
;   iscc /DAppVersion=X.Y.Z /DSourceExe=path\to\Something.exe /DOutputDir=dist packaging\windows\something.iss

#ifndef AppVersion
  #error AppVersion must be defined (/DAppVersion=X.Y.Z)
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\Something.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
; The AppId identifies Something for upgrades and uninstall; never change it.
AppId={{7B1137CB-5342-46DB-99FE-64FA8E1DB69C}
AppName=Something
AppVersion={#AppVersion}
AppVerName=Something {#AppVersion}
AppPublisher=realsgang
AppPublisherURL=https://github.com/realsgang
AppSupportURL=https://github.com/realsgang/Something/issues
AppUpdatesURL=https://github.com/realsgang/Something/releases
DefaultDirName={autopf}\Something
DefaultGroupName=Something
DisableProgramGroupPage=yes
; Installs for all users (Program Files) by default; the first page offers the current user instead.
; Fast NTFS indexing starts Something.exe elevated, so a copy that programs without administrator
; rights can replace (a per-user install) would let them gain those rights.
PrivilegesRequired=admin
; The startup entry below is the current user's in both kinds of install.
UsedUserAreasWarning=no
PrivilegesRequiredOverridesAllowed=dialog
; An existing install is upgraded where it is, per-user ones included, without asking again.
UsePreviousPrivileges=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\assets\logos\icon.ico
UninstallDisplayIcon={app}\Something.exe
UninstallDisplayName=Something
OutputDir={#OutputDir}
OutputBaseFilename=something-v{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Something may be running in the notification area; close it before replacing the exe.
CloseApplications=force
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
; Written by the app (Settings > Start with Windows); only removed here.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Something"; Flags: uninsdeletevalue dontcreatekey

[Icons]
Name: "{autoprograms}\Something"; Filename: "{app}\Something.exe"
Name: "{autodesktop}\Something"; Filename: "{app}\Something.exe"; Tasks: desktopicon

[UninstallRun]
; The scheduled task written by the app (Settings > Always use fast NTFS indexing), which only an
; install for all users can have.
Filename: "{app}\Something.exe"; Parameters: "--unregister-helper-task"; Flags: runhidden; RunOnceId: "HelperTask"; Check: IsAdminInstallMode

[Code]
// Started by Something itself to update it (src/update.rs).
function Updating(): Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

// It exits by itself, which saves its settings; CloseApplications would end it. Older versions do not
// know --quit, but they do not start an update either.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if Updating() and FileExists(ExpandConstant('{app}\Something.exe')) then
    if Exec(ExpandConstant('{app}\Something.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code <> 0) then
      Result := 'Something is still running. Save or discard your changes in its window, or have other users sign out, then update again.';
end;

// Files in use are not deleted, so Something has to exit first. It asks about unsaved edits itself.
function InitializeUninstall(): Boolean;
var
  Code: Integer;
begin
  Result := True;
  while Exec(ExpandConstant('{app}\Something.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code <> 0) do
    if SuppressibleMsgBox('Something is still running. Save or discard your changes in its window, or have other users sign out, then click Retry.',
      mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
    begin
      Result := False;
      Exit;
    end;
end;

[Run]
Filename: "{app}\Something.exe"; Description: "{cm:LaunchProgram,Something}"; Flags: nowait postinstall skipifsilent
; As the user, not with the installer's administrator rights.
Filename: "{app}\Something.exe"; Flags: nowait runasoriginaluser; Check: Updating
