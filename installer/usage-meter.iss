; Inno Setup 6 script for usage-meter.
; Build with scripts\build-installer.ps1, which compiles the release binaries and passes
; AppVersion and BinDir. Direct use:
;   ISCC.exe /DAppVersion=0.1.1 /DBinDir=..\target\release installer\usage-meter.iss

#ifndef AppVersion
  #define AppVersion "0.1.1"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif

#define AppName "Usage Meter"
#define WidgetExe "usage-meter.exe"
#define SettingsExe "usage-meter-settings.exe"
; Same value name the widget writes in src/platform/autostart.rs.
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define RunValue "usage-meter"

[Setup]
AppId={{6F2C3A1E-8B4D-4E1F-9C7A-2D5B8E3F4A61}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=usage-meter
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install into %LOCALAPPDATA%\Programs; no administrator rights needed.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir=..\dist
OutputBaseFilename=usage-meter-setup-{#AppVersion}
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\app.ico
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=no

[Languages]
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
korean.TaskAutostart=Windows 시작 시 자동 실행
korean.TaskDesktop=바탕 화면에 바로 가기 만들기
korean.SettingsShortcut=Usage Meter 설정
korean.LaunchWidget=Usage Meter 실행
korean.DeleteUserData=설정 파일과 캐시(%APPDATA%\usage-meter)도 삭제할까요?
english.TaskAutostart=Start with Windows
english.TaskDesktop=Create a desktop shortcut
english.SettingsShortcut=Usage Meter Settings
english.LaunchWidget=Launch Usage Meter
english.DeleteUserData=Also delete the settings and cache (%APPDATA%\usage-meter)?

[Tasks]
Name: "autostart"; Description: "{cm:TaskAutostart}"
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; Flags: unchecked

[Files]
Source: "{#BinDir}\{#WidgetExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\{#SettingsExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\app.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#WidgetExe}"; IconFilename: "{app}\app.ico"
Name: "{autoprograms}\{cm:SettingsShortcut}"; Filename: "{app}\{#SettingsExe}"; IconFilename: "{app}\app.ico"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#WidgetExe}"; IconFilename: "{app}\app.ico"; Tasks: desktopicon

[Run]
; The widget keeps `autostart` in config.toml as the source of truth and syncs the Run key to it
; on start, so the choice goes through the widget itself rather than a [Registry] entry.
Filename: "{app}\{#WidgetExe}"; Parameters: "--set-autostart on"; Flags: runhidden waituntilterminated; Tasks: autostart
Filename: "{app}\{#WidgetExe}"; Parameters: "--set-autostart off"; Flags: runhidden waituntilterminated; Tasks: not autostart
Filename: "{app}\{#WidgetExe}"; Description: "{cm:LaunchWidget}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Turns autostart off in config.toml too, so a later copy of the widget does not re-register it.
Filename: "{app}\{#WidgetExe}"; Parameters: "--set-autostart off"; Flags: runhidden waituntilterminated; RunOnceId: "DisableAutostart"

[Code]
// The widget and the settings app keep their exe files locked while running.
procedure StopRunningApps();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'),
    '/F /IM {#WidgetExe} /IM {#SettingsExe}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopRunningApps();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopRunningApps();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    // Fallback in case [UninstallRun] could not run the widget.
    RegDeleteValue(HKCU, '{#RunKey}', '{#RunValue}');
    DataDir := ExpandConstant('{userappdata}\usage-meter');
    if DirExists(DataDir) and
       (SuppressibleMsgBox(CustomMessage('DeleteUserData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
      DelTree(DataDir, True, True, True);
  end;
end;
