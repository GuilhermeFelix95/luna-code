#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef MyStageDir
  #define MyStageDir "..\dist\luna-code-v0.1.0-windows-x64"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif

[Setup]
AppId={{8F6E1A2D-5C4B-4E91-9A2B-1174B2F9E001}
AppName=Luna Code
AppVersion={#MyAppVersion}
AppPublisher=Luna Code
DefaultDirName={localappdata}\Programs\Luna Code
DefaultGroupName=Luna Code
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#MyOutputDir}
OutputBaseFilename=LunaCode-Setup-v{#MyAppVersion}-x64
SetupIconFile=..\crates\luna-ui\assets\luna.ico
UninstallDisplayIcon={app}\luna-app.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Adicionar 'luna' ao PATH do usuario (recomendado)"; GroupDescription: "Sistema"

[Files]
Source: "{#MyStageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Luna Code"; Filename: "{app}\luna-app.exe"
Name: "{autodesktop}\Luna Code"; Filename: "{app}\luna-app.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\luna-app.exe"; Description: "{cm:LaunchProgram,Luna Code}"; Flags: nowait postinstall skipifsilent

[Code]
procedure AddDirToUserPath(Dir: string);
var
  OldPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath) then
    OldPath := '';
  if Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(OldPath) + ';') > 0 then
    exit;
  if (OldPath <> '') and (OldPath[Length(OldPath)] <> ';') then
    OldPath := OldPath + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath + Dir);
end;

procedure RemoveDirFromUserPath(Dir: string);
var
  OldPath, Target, NewPath: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath) then
    exit;
  Target := ';' + OldPath + ';';
  P := Pos(';' + Lowercase(Dir) + ';', Lowercase(Target));
  if P = 0 then
    exit;
  Delete(Target, P, Length(Dir) + 1);
  NewPath := Copy(Target, 2, Length(Target) - 2);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddDirToUserPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveDirFromUserPath(ExpandConstant('{app}'));
end;
