Unicode True
!include "MUI2.nsh"

Name "MobaTerm"
OutFile "dist\MobaTerm-Rust-Setup-0.2.3.exe"
InstallDir "$LOCALAPPDATA\Programs\MobaTerm"
InstallDirRegKey HKCU "Software\MobaTerm" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "0.2.3.0"
VIAddVersionKey "ProductName" "MobaTerm"
VIAddVersionKey "FileDescription" "MobaTerm Rust SSH/SFTP terminal installer"
VIAddVersionKey "FileVersion" "0.2.3"

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\mobaterm.exe"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "English"

Section "MobaTerm" SecMain
  SetOutPath "$INSTDIR"
  File "target\x86_64-pc-windows-gnu\release\mobaterm.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\MobaTerm" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MobaTerm" "DisplayName" "MobaTerm 0.2.3"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MobaTerm" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MobaTerm" "DisplayVersion" "0.2.3"
  CreateDirectory "$SMPROGRAMS\MobaTerm"
  CreateShortcut "$SMPROGRAMS\MobaTerm\MobaTerm.lnk" "$INSTDIR\mobaterm.exe"
  CreateShortcut "$DESKTOP\MobaTerm.lnk" "$INSTDIR\mobaterm.exe"
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\mobaterm.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\MobaTerm\MobaTerm.lnk"
  RMDir "$SMPROGRAMS\MobaTerm"
  Delete "$DESKTOP\MobaTerm.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\MobaTerm"
  DeleteRegKey HKCU "Software\MobaTerm"
SectionEnd
