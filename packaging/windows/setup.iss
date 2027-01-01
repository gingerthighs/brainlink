; Windows installer, built with Inno Setup 6:
;   iscc /DVersion=1.2.3 packaging\windows\setup.iss
;
; Installs for the current user, without administrator rights. The folder is not
; below AppData on purpose: programs that are themselves store apps, such as
; some agents, get a private copy of AppData and would not see changes there.

#ifndef Version
  #error Call iscc with /DVersion=1.2.3
#endif
#define Root "..\.."

[Setup]
AppId={{6E0F4B1B-1E0E-4C53-9C53-5B8D5B0C7A11}
AppName=BrainLink
AppVersion={#Version}
AppVerName=BrainLink {#Version}
AppPublisher=BrainLink
AppPublisherURL=https://github.com/gingerthighs/brainlink
AppSupportURL=https://github.com/gingerthighs/brainlink/issues
AppUpdatesURL=https://github.com/gingerthighs/brainlink/releases
VersionInfoVersion={#Version}
DefaultDirName={%USERPROFILE}\.brainlink\bin
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#Root}\dist
OutputBaseFilename=BrainLink-{#Version}-setup
SetupIconFile={#Root}\crates\app\assets\brainlink.ico
UninstallDisplayIcon={app}\brainlink-app.exe
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
; Agents keep the program open. PrepareToInstall moves the files aside instead.
CloseApplications=no
RestartApplications=no

[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
de.Autostart=Mit Windows starten (empfohlen)
en.Autostart=Start with Windows (recommended)
de.Agents=Claude Code, Codex und OpenCode jetzt verbinden
en.Agents=Connect Claude Code, Codex and OpenCode now
de.Open=BrainLink öffnen
en.Open=Open BrainLink

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"
Name: "agents"; Description: "{cm:Agents}"

[Files]
Source: "{#Root}\target\release\brainlink.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\target\release\brainlink-app.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\BrainLink"; Filename: "{app}\brainlink-app.exe"; WorkingDir: "{%USERPROFILE}"
Name: "{userstartup}\BrainLink"; Filename: "{app}\brainlink-app.exe"; Parameters: "background"; WorkingDir: "{%USERPROFILE}"; Tasks: autostart

[Run]
Filename: "{app}\brainlink.exe"; Parameters: "start"; Flags: runhidden
Filename: "{app}\brainlink.exe"; Parameters: "setup"; Flags: runhidden; Tasks: agents
; "updated" closes a window of the version before, which would stay otherwise.
Filename: "{app}\brainlink-app.exe"; Parameters: "updated"; Description: "{cm:Open}"; Flags: postinstall nowait skipifsilent
Filename: "{app}\brainlink-app.exe"; Parameters: "updated"; Flags: nowait; Check: Relaunch

[UninstallRun]
Filename: "{app}\brainlink.exe"; Parameters: "setup --remove"; Flags: runhidden; RunOnceId: "agents"
Filename: "{app}\brainlink.exe"; Parameters: "stop"; Flags: runhidden; RunOnceId: "stop"

[UninstallDelete]
Type: files; Name: "{app}\*.old"

[Code]
function Relaunch: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/RELAUNCH') = 0 then
      Result := True;
end;

procedure RemoveOld;
var
  Found: TFindRec;
begin
  if FindFirst(ExpandConstant('{app}\*.old'), Found) then
  try
    repeat
      // Fails for a program that an agent still has open. Next time, then.
      DeleteFile(ExpandConstant('{app}\') + Found.Name);
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ A running program cannot be replaced, but it can be renamed. }
procedure MoveAside(Name: String);
var
  Path: String;
begin
  Path := ExpandConstant('{app}\') + Name;
  if FileExists(Path) then
    RenameFile(Path, Path + '.' + GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old');
end;

procedure StopService;
var
  Code: Integer;
begin
  if FileExists(ExpandConstant('{app}\brainlink.exe')) then
    Exec(ExpandConstant('{app}\brainlink.exe'), 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  StopService;
  RemoveOld;
  MoveAside('brainlink.exe');
  MoveAside('brainlink-app.exe');
end;

{ The folder goes into the search path of the user, as its own entry. }
procedure ChangePath(Add: Boolean);
var
  Old, New, Entry, Dir: String;
  At: Integer;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Old) then
    Old := '';
  New := '';
  while Old <> '' do
  begin
    At := Pos(';', Old);
    if At = 0 then
      At := Length(Old) + 1;
    Entry := Copy(Old, 1, At - 1);
    Delete(Old, 1, At);
    if (Entry <> '') and (CompareText(RemoveBackslashUnlessRoot(Entry), Dir) <> 0) then
      New := New + Entry + ';';
  end;
  if Add then
    New := New + Dir
  else
    Delete(New, Length(New), 1);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', New);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then
    ChangePath(True);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
    ChangePath(False);
end;
