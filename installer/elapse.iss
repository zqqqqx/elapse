; Elapse – Windows installer (Inno Setup 6)
; Installs per user without administrator rights, so the built-in updater
; can replace the program files.
;
; Build:  iscc /DAppVersion=0.11.1 /DSrcDir=..\pkg installer\elapse.iss
;
; Up to 0.28 the program was called Cutline. The AppId stays the same, so this setup installs
; over an existing Cutline installation (into its folder, Programs\Cutline), replaces its
; shortcuts and moves the file association to elapse.exe. cutline.exe stays as a starter for
; elapse.exe: pinned taskbar icons and other programs that call it keep working.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SrcDir
  #define SrcDir "..\pkg"
#endif

[Setup]
AppId={{55642BD8-4DC5-482E-8BD3-4B4885E46728}
AppName=Elapse
AppVersion={#AppVersion}
AppVerName=Elapse {#AppVersion}
AppPublisher=Elapse contributors
AppComments=The open video editor for creators. Easy to use, fast, and entirely on your machine.
VersionInfoDescription=Elapse – the open video editor for creators
AppPublisherURL=https://elapse-studio.com
AppSupportURL=https://github.com/zqqqqx/elapse/issues
AppUpdatesURL=https://github.com/zqqqqx/elapse/releases
; new installations; an existing (Cutline) installation keeps its folder (UsePreviousAppDir)
DefaultDirName={localappdata}\Programs\Elapse
DefaultGroupName=Elapse
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..
OutputBaseFilename=elapse-windows-x64-setup
SetupIconFile=..\assets\elapse.ico
UninstallDisplayIcon={app}\elapse.exe
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
CloseApplications=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
en.AssocTask=Open project files (.elapse, .cutline) with Elapse
de.AssocTask=Projektdateien (.elapse, .cutline) mit Elapse öffnen
en.ProjectType=Elapse project
de.ProjectType=Elapse-Projekt

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "assoc"; Description: "{cm:AssocTask}"

[InstallDelete]
; shortcuts of the Cutline installation (replaced by the Elapse ones below)
Type: files; Name: "{autoprograms}\Cutline.lnk"
Type: files; Name: "{autodesktop}\Cutline.lnk"

[Files]
Source: "{#SrcDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Elapse"; Filename: "{app}\elapse.exe"
Name: "{autodesktop}\Elapse"; Filename: "{app}\elapse.exe"; Tasks: desktopicon

[Registry]
; the association of the Cutline installation goes away
Root: HKA; Subkey: "Software\Classes\Cutline.Project"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\.cutline\OpenWithProgids"; ValueType: none; ValueName: "Cutline.Project"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\Applications\cutline.exe"; ValueType: none; Flags: deletekey
; File association per user (HKCU via HKA when installed without admin rights); old projects too
Root: HKA; Subkey: "Software\Classes\.elapse"; ValueType: string; ValueName: ""; ValueData: "Elapse.Project"; Flags: uninsdeletevalue; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\.elapse\OpenWithProgids"; ValueType: string; ValueName: "Elapse.Project"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\.cutline"; ValueType: string; ValueName: ""; ValueData: "Elapse.Project"; Flags: uninsdeletevalue; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\.cutline\OpenWithProgids"; ValueType: string; ValueName: "Elapse.Project"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Elapse.Project"; ValueType: string; ValueName: ""; ValueData: "{cm:ProjectType}"; Flags: uninsdeletekey; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Elapse.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\elapse.exe,0"; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Elapse.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\elapse.exe"" ""%1"""; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Applications\elapse.exe\SupportedTypes"; ValueType: string; ValueName: ".elapse"; ValueData: ""; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\elapse.exe\SupportedTypes"; ValueType: string; ValueName: ".cutline"; ValueData: ""; Flags: uninsdeletekey

[Run]
Filename: "{app}\elapse.exe"; Description: "{cm:LaunchProgram,Elapse}"; Flags: nowait postinstall skipifsilent
