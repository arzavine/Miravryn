; Compiled by scripts\package-windows.ps1, which supplies the defines below.
#ifndef Stage
  #error Run scripts\package-windows.ps1 instead of compiling this script directly.
#endif

[Setup]
AppId={{6F5A1E0C-3B7D-4C1B-9E62-7D4A0F2B9C51}
AppName=Miravryn
AppVersion={#AppVersion}
AppVerName=Miravryn {#AppVersion}
AppPublisher=Miravryn Contributors
AppComments=Beyond Mirroring.
VersionInfoVersion={#NumericVersion}
VersionInfoProductName=Miravryn
VersionInfoProductTextVersion={#AppVersion}
VersionInfoDescription=Miravryn Setup
DefaultDirName={localappdata}\Programs\Miravryn
DefaultGroupName=Miravryn
DisableProgramGroupPage=yes
DisableDirPage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#Output}
OutputBaseFilename={#OutputName}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\Miravryn Launcher.exe
UninstallDisplayName=Miravryn {#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[InstallDelete]
; Stale license texts from an earlier version must not linger after an upgrade.
Type: filesandordirs; Name: "{app}\licenses"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Miravryn"; Filename: "{app}\Miravryn Launcher.exe"; Comment: "Beyond Mirroring."
Name: "{autodesktop}\Miravryn"; Filename: "{app}\Miravryn Launcher.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Miravryn Launcher.exe"; Description: "Launch Miravryn"; Flags: nowait postinstall skipifsilent

[Code]
// Returns how many processes run this exact file. Only the copy inside the install folder
// is ever matched, so other ADB installations and their servers are left alone.
function InstalledProcesses(const FileName: String; Stop: Boolean): Integer;
var
  Locator, Service, Items, Item: Variant;
  Index: Integer;
  Path: String;
begin
  Result := 0;
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\cimv2');
    Items := Service.ExecQuery('SELECT * FROM Win32_Process WHERE Name = ''' + FileName + '''');
    for Index := 0 to Items.Count - 1 do
    begin
      try
        Item := Items.ItemIndex(Index);
        Path := Item.ExecutablePath;
        if CompareText(Path, ExpandConstant('{app}\') + FileName) = 0 then
        begin
          Result := Result + 1;
          if Stop then
            Item.Terminate();
        end;
      except
        // Processes of other users expose no executable path.
      end;
    end;
  except
    Log('Process query unavailable: ' + GetExceptionMessage);
  end;
end;

procedure StopBundledAdb();
begin
  if InstalledProcesses('adb.exe', True) > 0 then
    Sleep(1000);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopBundledAdb();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and (InstalledProcesses('Miravryn Launcher.exe', False) + InstalledProcesses('miravryn.exe', False) > 0) do
    Result := SuppressibleMsgBox('Close Miravryn before uninstalling it.', mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    StopBundledAdb();
end;
