; Yansi Host installer for Windows (NSIS 3, experimental host). Per-user install, no admin rights.
;   makensis -DVERSION=1.0.2 -DSRC=<dir with yansi-host.exe + README.txt> -DICON=<yansi.ico> -DOUTFILE=<installer.exe> yansi-host.nsi
; Silent: installer.exe /S (add /UPDATE to start the host again afterwards).
; Never name the output *-windows-x64-setup.exe: the client updater installs that asset.

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !error "pass -DVERSION=x.y.z"
!endif

Name "Yansi Host"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Yansi Host"
InstallDirRegKey HKCU "Software\Yansi Host" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "Yansi Host ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Yansi Host"
VIAddVersionKey "CompanyName" "Erdevir Labs"
VIAddVersionKey "FileDescription" "Yansi Host setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"

!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Yansi Host"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Install Yansi Host ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Yansi Host shares this PC's screen, keyboard and mouse with your paired Yansi devices (Windows, Mac, Android), at home or over the internet.$\r$\n$\r$\nExperimental: the lock screen, UAC prompts and apps running as administrator cannot be controlled. When Windows Firewall asks, allow Yansi Host on private networks.$\r$\n$\r$\nClick Install to continue."
!define MUI_FINISHPAGE_RUN "$INSTDIR\yansi-host.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Yansi Host"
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

Section "Yansi Host" SecMain
  SetShellVarContext current
  ; Close a running host so yansi-host.exe can be replaced.
  nsExec::Exec 'taskkill /IM yansi-host.exe /F'
  Pop $0
  Sleep 400

  SetOutPath "$INSTDIR"
  SetOverwrite on
  ClearErrors
  File "${SRC}\yansi-host.exe"
  IfErrors 0 copied
    ; Still locked: wait a little and try once more.
    Sleep 1500
    ClearErrors
    File "${SRC}\yansi-host.exe"
    IfErrors 0 copied
      Abort "Could not replace yansi-host.exe. Quit Yansi Host from the tray and run the setup again."
  copied:
  File "/oname=README.txt" "${SRC}\README.txt"
  File "/oname=yansi.ico" "${ICON}"
  WriteUninstaller "$INSTDIR\Uninstall Yansi Host.exe"

  CreateShortCut "$SMPROGRAMS\Yansi Host.lnk" "$INSTDIR\yansi-host.exe" "" "$INSTDIR\yansi-host.exe" 0
  ${If} $IsUpdate == 0
    CreateShortCut "$DESKTOP\Yansi Host.lnk" "$INSTDIR\yansi-host.exe" "" "$INSTDIR\yansi-host.exe" 0
  ${EndIf}

  WriteRegStr HKCU "Software\Yansi Host" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "Yansi Host"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Erdevir Labs"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\yansi-host.exe,0"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "https://github.com/serdevir91/yansi"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall Yansi Host.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall Yansi Host.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Function .onInstSuccess
  ; Silent update: start the new host again.
  ${If} $IsUpdate == 1
    Exec '"$INSTDIR\yansi-host.exe"'
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  nsExec::Exec 'taskkill /IM yansi-host.exe /F'
  Pop $0
  Sleep 400
  Delete "$INSTDIR\yansi-host.exe"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\yansi.ico"
  Delete "$INSTDIR\Uninstall Yansi Host.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Yansi Host.lnk"
  Delete "$DESKTOP\Yansi Host.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\Yansi Host"
  ; The host adds itself here when "Start at login" is on.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Yansi Host"
  ; Paired devices, keys and settings stay in %APPDATA%\Yansi Host (delete that folder to forget them).
SectionEnd
