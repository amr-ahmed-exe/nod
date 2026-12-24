Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
Name "Nod"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\nod"
InstallDirRegKey HKCU "Software\nod" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails hide
AutoCloseWindow true
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckInstallDirectory
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP "Nod requires a 64-bit Windows computer." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  Call RefuseOriginalNod
FunctionEnd

Function RefuseOriginalNod
  SetShellVarContext current
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "Publisher"
  StrCmp $0 "n8n GmbH" original_installed
  IfFileExists "$APPDATA\Nod\database\state.json" original_absent
  IfFileExists "$APPDATA\Nod\profiles\local\profile.json" original_data
  IfFileExists "$APPDATA\Nod\profiles\local\database\state.json" original_data original_absent
  original_installed:
    MessageBox MB_ICONSTOP "The original Nod by n8n is installed. Both use the same folders and the same private computer, so Setup stops here and changes nothing.$\r$\n$\r$\nTo install this Nod:$\r$\n1. In the original, open Settings, Privacy & data, and select Remove all data. Skip this step to keep its data.$\r$\n2. Turn it off and uninstall it in Windows Settings > Apps.$\r$\n3. Delete the folder %APPDATA%\nod, or rename it to keep what is in it.$\r$\n4. Run this Setup again." /SD IDOK
    SetErrorLevel 1
    Abort
  original_data:
    MessageBox MB_ICONSTOP "The original Nod by n8n left data in %APPDATA%\nod. This Nod would use the same folder and private computer, so Setup stops here and changes nothing.$\r$\n$\r$\nTo install this Nod, delete that folder, or rename it (for example to nod-original) to keep what is in it. Then run this Setup again." /SD IDOK
    SetErrorLevel 1
    Abort
  original_absent:
FunctionEnd

Function .onInstSuccess
  IfSilent installed
  Exec '"$INSTDIR\nod.exe"'
  installed:
FunctionEnd

Function CheckInstallDirectory
  IfFileExists "$INSTDIR\.nod-installation" directory_ready
  FindFirst $0 $1 "$INSTDIR\*"
  directory_next:
    StrCmp $1 "" directory_empty
    StrCmp $1 "." directory_continue
    StrCmp $1 ".." directory_continue
    FindClose $0
    MessageBox MB_ICONSTOP "Choose an empty folder for Nod. The selected folder contains other files." /SD IDOK
    SetErrorLevel 1
    Abort
  directory_continue:
    FindNext $0 $1
    Goto directory_next
  directory_empty:
    FindClose $0
  directory_ready:
    SetErrorLevel 0
    ClearErrors
FunctionEnd

!macro CLOSE_NOD UN
Function ${UN}CloseNod
  IfFileExists "$INSTDIR\nod.exe" 0 nod_closed
  StrCpy $1 0
  nod_check:
    ClearErrors
    FileOpen $0 "$INSTDIR\nod.exe" a
    IfErrors nod_running
    FileClose $0
    Goto nod_closed
  nod_running:
    IntCmp $1 0 0 nod_wait nod_wait
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Nod is still running. Select OK to quit Nod and continue." /SD IDOK IDOK nod_quit
    SetErrorLevel 1
    Abort
  nod_quit:
    DetailPrint "Closing running Nod instance..."
    Exec '"$INSTDIR\nod.exe" --quit'
  nod_wait:
    IntOp $1 $1 + 1
    IntCmp $1 40 nod_stuck 0 nod_stuck
    Sleep 250
    Goto nod_check
  nod_stuck:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Nod is still running. Select its icon in the taskbar tray, choose Turn Off Nod, then click Retry." /SD IDCANCEL IDRETRY nod_retry
    SetErrorLevel 1
    Abort
  nod_retry:
    StrCpy $1 1
    Goto nod_check
  nod_closed:
  SetShellVarContext current
  IfFileExists "$APPDATA\Nod\database\data\postmaster.pid" 0 postgres_closed
  IfFileExists "$INSTDIR\postgres\bin\pg_ctl.exe" 0 postgres_closed
    DetailPrint "Stopping Nod's database..."
    nsExec::Exec '"$INSTDIR\postgres\bin\pg_ctl.exe" stop --pgdata "$APPDATA\Nod\database\data" --mode fast --wait --timeout 60'
    Pop $0
  postgres_closed:
  ClearErrors
FunctionEnd
!macroend
!insertmacro CLOSE_NOD ""
!insertmacro CLOSE_NOD "un."

Section "nod"
  Call CheckInstallDirectory
  Call CloseNod
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  FileOpen $0 "$INSTDIR\.nod-installation" w
  FileWrite $0 "nod-win32-x64"
  FileClose $0
  IfErrors 0 directory_marked
    SetErrorLevel 1
    Abort
  directory_marked:
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  File /r "${APP_DIR}\*"
  IfFileExists "$INSTDIR\postgres\bin\initdb.exe" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\postgres.exe" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\pg_ctl.exe" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\libpq.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\libintl-9.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\libiconv-2.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\libcrypto-3-x64.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\libssl-3-x64.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\icuuc67.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\icudt67.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\vcruntime140.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\vcruntime140_1.dll" 0 install_incomplete
  IfFileExists "$INSTDIR\postgres\bin\msvcp140.dll" 0 install_incomplete
  Goto install_complete
  install_incomplete:
    MessageBox MB_ICONSTOP "Nod's database files did not install completely. Check whether security software quarantined files in the Nod folder, then run this installer again." /SD IDOK
    SetErrorLevel 1
    Abort
  install_complete:
  IfFileExists "$EXEDIR\nod-Runtime-win32-x64.tar.gz" 0 runtime_copied
    CreateDirectory "$INSTDIR\resources\engine\windows-runtime"
    ClearErrors
    CopyFiles /SILENT "$EXEDIR\nod-Runtime-win32-x64.tar.gz" "$INSTDIR\resources\engine\windows-runtime\guest.tar.gz"
    IfErrors 0 runtime_copied
      MessageBox MB_ICONSTOP "Nod could not copy its runtime archive. Check free disk space, then run this installer again." /SD IDOK
      SetErrorLevel 1
      Abort
  runtime_copied:
  IfFileExists "$EXEDIR\runtime-win32-x64.json" 0 runtime_descriptor_copied
    CopyFiles /SILENT "$EXEDIR\runtime-win32-x64.json" "$INSTDIR\resources\engine\windows-runtime\manifest.json"
    IfErrors 0 runtime_descriptor_copied
      MessageBox MB_ICONSTOP "Nod could not copy its runtime manifest. Check free disk space, then run this installer again." /SD IDOK
      SetErrorLevel 1
      Abort
  runtime_descriptor_copied:
  CreateDirectory "$SMPROGRAMS\Nod"
  CreateShortcut "$SMPROGRAMS\Nod\Nod.lnk" "$INSTDIR\nod.exe" "" "$INSTDIR\nod.exe" 0
  CreateShortcut "$SMPROGRAMS\Nod\Uninstall.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\Uninstall.exe" 0
  CreateShortcut "$DESKTOP\Nod.lnk" "$INSTDIR\nod.exe" "" "$INSTDIR\nod.exe" 0
  WriteRegStr HKCU "Software\nod" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "DisplayName" "Nod"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "Publisher" "amr-ahmed-exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "DisplayIcon" "$INSTDIR\nod.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Call un.CloseNod
  SetShellVarContext current
  IfFileExists "$INSTDIR\nod.exe" remove_computer
    MessageBox MB_ICONSTOP "Nod could not find nod.exe, so its private computer cannot be removed safely. Reinstall Nod, then run the uninstaller again." /SD IDOK
    SetErrorLevel 1
    Abort
  remove_computer:
  ExecWait '"$INSTDIR\nod.exe" --uninstall' $0
  IntCmp $0 0 computer_removed
    MessageBox MB_ICONSTOP "Nod could not remove its private computer. Your data was kept. Close Nod, check WSL, then run the uninstaller again." /SD IDOK
    SetErrorLevel 1
    Abort
  computer_removed:
  RMDir /r "$APPDATA\nod"
  RMDir /r "$LOCALAPPDATA\nod"
  Delete "$DESKTOP\Nod.lnk"
  Delete "$SMPROGRAMS\Nod\Nod.lnk"
  Delete "$SMPROGRAMS\Nod\Uninstall.lnk"
  RMDir "$SMPROGRAMS\Nod"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Nod"
  IfFileExists "$INSTDIR\.nod-installation" 0 files_removed
    RMDir /r "$INSTDIR"
  files_removed:
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\nod"
  DeleteRegKey HKCU "Software\nod"
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\com.nodrs.chrome"
  DeleteRegKey HKCU "Software\Chromium\NativeMessagingHosts\com.nodrs.chrome"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\com.nodrs.chrome"
  DeleteRegKey HKCU "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nodrs.chrome"
SectionEnd
