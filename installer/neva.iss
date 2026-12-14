; Installer NeVa Agents (Inno Setup 6). Dibangun oleh .github/workflows/release.yml dari folder ..\stage
#ifndef AppVersion
  #define AppVersion "2.0.0"
#endif
#ifndef NumVersion
  #define NumVersion "2.0.0.0"
#endif

[Setup]
AppId={{B7C1E0A4-5E0B-4F5B-9F52-6E7A7D1C4A21}
AppName=NeVa Agents
AppVersion={#AppVersion}
VersionInfoVersion={#NumVersion}
AppPublisher=NeVa Agents
; Per pengguna: tidak perlu hak admin, dan folder aplikasi bisa ditulis (pengaturan & data default ada di sini).
PrivilegesRequired=lowest
DefaultDirName={code:DefaultAppDir}\NeVa Agents
DisableDirPage=no
UsePreviousAppDir=yes
DefaultGroupName=NeVa Agents
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=NeVa-Agents-Setup-{#AppVersion}
SetupIconFile=..\build\icon.ico
UninstallDisplayIcon={app}\neva-agents.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes

[Languages]
; Inno Setup tidak membawa terjemahan Indonesia secara resmi; wizard memakai bahasa Inggris,
; aplikasinya sendiri berbahasa Indonesia.
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Buat pintasan di Desktop"; GroupDescription: "Pintasan:"

; Mesin bawaan installer diganti utuh saat memperbarui, supaya DLL versi lama tidak tertinggal/tercampur.
; Hanya dua folder ini; data pengguna tidak disentuh.
[InstallDelete]
Type: filesandordirs; Name: "{app}\engine\llama.cpp-cpu"
Type: filesandordirs; Name: "{app}\engine\llama.cpp-vulkan"

[Files]
Source: "..\stage\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion createallsubdirs

[Icons]
Name: "{group}\NeVa Agents"; Filename: "{app}\neva-agents.exe"
Name: "{autodesktop}\NeVa Agents"; Filename: "{app}\neva-agents.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\redist\MicrosoftEdgeWebview2Setup.exe"; Parameters: "/silent /install"; StatusMsg: "Memasang WebView2 Runtime..."; Flags: waituntilterminated; Check: NeedsWebView2
Filename: "{app}\neva-agents.exe"; Description: "Jalankan NeVa Agents"; Flags: nowait postinstall skipifsilent
; Setelah pembaruan senyap dari dalam aplikasi, buka kembali otomatis.
Filename: "{app}\neva-agents.exe"; Flags: nowait; Check: WizardSilent

[Code]
const
  WV2 = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasWV2(Root: Integer; Sub: String): Boolean;
var V: String;
begin
  Result := RegQueryStringValue(Root, Sub, 'pv', V) and (V <> '') and (V <> '0.0.0.0');
end;

function NeedsWebView2: Boolean;
begin
  Result := not DirExists(ExpandConstant('{app}\webview2-runtime')) and not (HasWV2(HKLM32, WV2) or HasWV2(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'));
end;

function GetDriveTypeW(lpRootPathName: String): Cardinal; external 'GetDriveTypeW@kernel32.dll stdcall';

// Folder bawaan: drive tetap NON-sistem dengan ruang kosong terbesar (mis. D:), supaya drive C tidak terisi.
// Bila hanya ada drive sistem, pakai lokasi biasa per pengguna. Pengguna tetap bisa mengganti di wizard.
function DefaultAppDir(Param: String): String;
var
  I: Integer;
  Root, SysDrive, BestRoot: String;
  Free, Total, Best: Cardinal;
begin
  SysDrive := Uppercase(ExtractFileDrive(ExpandConstant('{sys}')));
  BestRoot := '';
  Best := 0;
  for I := Ord('C') to Ord('Z') do
  begin
    Root := Chr(I) + ':\';
    if (Uppercase(Chr(I) + ':') <> SysDrive) and (GetDriveTypeW(Root) = 3) then
      if GetSpaceOnDisk(Root, True, Free, Total) and (Free > Best) then
      begin
        Best := Free;
        BestRoot := Root;
      end;
  end;
  if BestRoot <> '' then
    Result := BestRoot + 'Apps'
  else
    Result := ExpandConstant('{autopf}');
end;

// Saat uninstall: tawarkan menghapus ruang kerja neva-box. Tanpa ini, folder data ikut terhapus tetapi distro tetap terdaftar di WSL
// ("yatim"), dan pemasangan ulang gagal dengan ERROR_PATH_NOT_FOUND.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    if not UninstallSilent then
      if MsgBox('Hapus juga ruang kerja neva-box? Isinya (repo dan berkas di dalamnya) ikut hilang.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        Exec(ExpandConstant('{sys}\wsl.exe'), '--unregister neva-box', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
end;
