Unicode true
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!ifndef APP_EXE
  !error "APP_EXE is required"
!endif
!ifndef OUTPUT
  !error "OUTPUT is required"
!endif
!ifndef APP_VERSION
  !error "APP_VERSION is required"
!endif

Name "Organazio"
OutFile "${OUTPUT}"
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall normal
UninstPage uninstConfirm
UninstPage instfiles
SetCompressor /SOLID lzma
InstallDir "$LOCALAPPDATA\Programs\Organazio"
Var Startup
Var Parameters
Var Registered

Function .onInit
  SetShellVarContext current
  ${GetParameters} $Parameters
  ClearErrors
  ${GetOptions} $Parameters "/STARTUP=" $Startup
  ${If} ${Errors}
    StrCpy $Startup "1"
  ${EndIf}
  ; This is an internal payload, not the user-facing setup.
  ; Rust validates ownership, location, and graceful shutdown before invoking it.
  ReadRegStr $Registered HKCU "Software\Organazio" "InstallDir"
  ${If} $Registered != ""
  ${AndIf} $Registered != $INSTDIR
    SetErrorLevel 5
    Abort
  ${EndIf}
  ${GetParent} "$INSTDIR" $0
  ${If} $0 == ""
    SetErrorLevel 6
    Abort
  ${EndIf}
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  ClearErrors
  IfFileExists "$INSTDIR\organazio.exe" 0 copy_new
    Delete "$INSTDIR\organazio.previous.exe"
    Rename "$INSTDIR\organazio.exe" "$INSTDIR\organazio.previous.exe"
    IfErrors failed
  copy_new:
  ClearErrors
  File /oname=organazio.exe "${APP_EXE}"
  IfErrors rollback
  File /oname=README.md "..\README.md"
  IfErrors rollback
  File /oname=LICENSE "..\LICENSE"
  IfErrors rollback
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors rollback
  ClearErrors
  WriteRegStr HKCU "Software\Organazio" "InstallDir" "$INSTDIR"
  WriteRegDWORD HKCU "Software\Organazio" "Startup" $Startup
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "DisplayName" "Organazio"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "Publisher" "dotliberty"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "DisplayIcon" "$INSTDIR\organazio.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio" "NoRepair" 1
  CreateShortcut "$SMPROGRAMS\Organazio.lnk" "$INSTDIR\organazio.exe"
  ${If} $Startup == "1"
    CreateShortcut "$SMSTARTUP\Organazio.lnk" "$INSTDIR\organazio.exe"
  ${Else}
    Delete "$SMSTARTUP\Organazio.lnk"
  ${EndIf}
  IfErrors rollback
  Delete "$INSTDIR\organazio.previous.exe"
  SetErrorLevel 0
  Goto done
  rollback:
    Delete "$INSTDIR\organazio.exe"
    IfFileExists "$INSTDIR\organazio.previous.exe" 0 failed
    Rename "$INSTDIR\organazio.previous.exe" "$INSTDIR\organazio.exe"
  failed:
    SetErrorLevel 1
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ReadRegStr $0 HKCU "Software\Organazio" "InstallDir"
  ${If} $0 != $INSTDIR
    SetErrorLevel 2
    Abort
  ${EndIf}
  ; Only the installed manager may request its own normal Exit action.
  ExecWait '"$INSTDIR\organazio.exe" --prepare-install "$INSTDIR"' $1
  ${If} $1 != 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "Close Organazio normally before uninstalling."
    SetErrorLevel 3
    Abort
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\organazio.exe"
  ${If} ${Errors}
    SetErrorLevel 4
    Abort
  ${EndIf}
  Delete "$SMSTARTUP\Organazio.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Organazio"
  DeleteRegKey HKCU "Software\Organazio"
  Delete "$SMPROGRAMS\Organazio.lnk"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  ; Never recursively remove a user-selected folder.
  RMDir "$INSTDIR"
  SetErrorLevel 0
SectionEnd
