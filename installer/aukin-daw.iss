; Instalador de Aukin DAW (Inno Setup 6).
; Compilar:  iscc installer\aukin-daw.iss /DAppVersion=0.1.0
; Espera los .exe en target\release (cambiar con /DSourceDir=...).

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif

[Setup]
AppId={{BA0FCBE9-E15E-4F0C-9453-2C5D1598B6CC}
AppName=Aukin DAW
AppVersion={#AppVersion}
AppVerName=Aukin DAW {#AppVersion}
AppPublisher=Aukin Labs
AppPublisherURL=https://github.com/Aukin-Labs/Aukin-DAW
AppSupportURL=https://github.com/Aukin-Labs/Aukin-DAW/issues
DefaultDirName={autopf}\Aukin DAW
DefaultGroupName=Aukin DAW
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\aukin-daw.exe
UninstallDisplayName=Aukin DAW
SetupIconFile=..\assets\icon.ico
OutputDir=..\dist
OutputBaseFilename=Aukin-DAW-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Por defecto se instala solo para el usuario, sin pedir administrador. El asistente ofrece instalarlo para todos.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ChangesAssociations=yes
CloseApplications=yes
VersionInfoVersion={#AppVersion}
VersionInfoCompany=Aukin Labs
VersionInfoDescription=Instalador de Aukin DAW

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "associate"; Description: "Abrir los archivos .aukin con Aukin DAW"; GroupDescription: "Archivos:"

[Files]
Source: "{#SourceDir}\aukin-daw.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\aukinctl.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\aukin-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.es.md"; DestDir: "{app}"; Flags: ignoreversion isreadme
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\assets\models\LICENSE-beat-this.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\LICENSE-signalsmith-stretch.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Aukin DAW"; Filename: "{app}\aukin-daw.exe"
Name: "{group}\Aukin DAW (con control remoto)"; Filename: "{app}\aukin-daw.exe"; Parameters: "--control"
Name: "{group}\Desinstalar Aukin DAW"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Aukin DAW"; Filename: "{app}\aukin-daw.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.aukin"; ValueType: string; ValueData: "AukinDAW.Song"; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AukinDAW.Song"; ValueType: string; ValueData: "Canción de Aukin DAW"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AukinDAW.Song\DefaultIcon"; ValueType: string; ValueData: "{app}\aukin-daw.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\AukinDAW.Song\shell\open\command"; ValueType: string; ValueData: """{app}\aukin-daw.exe"" ""%1"""; Tasks: associate

[Run]
Filename: "{app}\aukin-daw.exe"; Description: "{cm:LaunchProgram,Aukin DAW}"; Flags: nowait postinstall skipifsilent
; Actualización pedida desde la app con «Instalar y reiniciar».
Filename: "{app}\aukin-daw.exe"; Flags: nowait skipifnotsilent; Check: Relaunch


; Los ajustes, la playlist y las copias de respaldo viven en %APPDATA%\Aukin DAW y no se borran al desinstalar.

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;
