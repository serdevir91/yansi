; Yansi installer for Windows (NSIS 3). Per-user install, no admin rights needed,
; so the in-app updater can run it silently.
;   makensis -DVERSION=1.0.1 -DSRC=<dir with yansi.exe + README.txt> -DICON=<yansi.ico> -DOUTFILE=<setup.exe> yansi.nsi
; Silent update (used by Yansi itself): setup.exe /S /UPDATE

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !error "pass -DVERSION=x.y.z"
!endif

Name "Yansi"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Yansi"
InstallDirRegKey HKCU "Software\Yansi" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "Yansi ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Yansi"
VIAddVersionKey "CompanyName" "Erdevir Labs"
VIAddVersionKey "FileDescription" "Yansi setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"

!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Yansi"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Install Yansi ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Yansi lets you see and control your Mac from this PC, at home or over the internet.$\r$\n$\r$\nOn the Mac, install Yansi Host first (see the project page). When Windows Firewall asks, allow Yansi on private networks.$\r$\n$\r$\nClick Install to continue."
!define MUI_FINISHPAGE_RUN "$INSTDIR\yansi.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Yansi"
!define MUI_FINISHPAGE_LINK "Project page"
!define MUI_FINISHPAGE_LINK_LOCATION "https://github.com/serdevir91/yansi"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var IsUpdate

Function .onInit
  StrCpy $IsUpdate 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  IfErrors +2
  StrCpy $IsUpdate 1
FunctionEnd

Section "Yansi" SecMain
  SetShellVarContext current
  ; Close a running Yansi so yansi.exe can be replaced (the updater has already quit).
  nsExec::Exec 'taskkill /IM yansi.exe /F'
  Pop $0
  Sleep 400

  SetOutPath "$INSTDIR"
  SetOverwrite on
  ClearErrors
  File "${SRC}\yansi.exe"
  IfErrors 0 copied
    ; Still locked: wait a little and try once more.
    Sleep 1500
    ClearErrors
    File "${SRC}\yansi.exe"
    IfErrors 0 copied
      Abort "Could not replace yansi.exe. Close Yansi and run the setup again."
  copied:
  File "/oname=README.txt" "${SRC}\README.txt"
  File "/oname=yansi.ico" "${ICON}"
  WriteUninstaller "$INSTDIR\Uninstall Yansi.exe"

  CreateShortCut "$SMPROGRAMS\Yansi.lnk" "$INSTDIR\yansi.exe" "" "$INSTDIR\yansi.exe" 0
  ${If} $IsUpdate == 0
    CreateShortCut "$DESKTOP\Yansi.lnk" "$INSTDIR\yansi.exe" "" "$INSTDIR\yansi.exe" 0
  ${EndIf}

  WriteRegStr HKCU "Software\Yansi" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "Yansi"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Erdevir Labs"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\yansi.exe,0"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "https://github.com/serdevir91/yansi"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall Yansi.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall Yansi.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Function .onInstSuccess
  ; Silent update: start the new version again.
  ${If} $IsUpdate == 1
    Exec '"$INSTDIR\yansi.exe"'
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  nsExec::Exec 'taskkill /IM yansi.exe /F'
  Pop $0
  Sleep 400
  Delete "$INSTDIR\yansi.exe"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\yansi.ico"
  Delete "$INSTDIR\Uninstall Yansi.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Yansi.lnk"
  Delete "$DESKTOP\Yansi.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\Yansi"
  ; Saved Macs and settings stay in %APPDATA%\Yansi (delete that folder to forget them).
SectionEnd
