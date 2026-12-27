Unicode True
SetCompressor /SOLID lzma
SetCompressorDictSize 64
!include "LogicLib.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

Name "${NAME}"
Icon "${ICON}"
UninstallIcon "${ICON}"
OutFile "${OUTPUT}"
BrandingText "Free software: GPL-3.0-or-later"
InstallDir "$LOCALAPPDATA\Programs\CopperCraft"
RequestExecutionLevel user

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK "CopperCraft requires 64-bit Windows."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

; "Restart to Update" passes /REOPEN. The old program is still there after a failure, so open that.
!macro Reopen
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/REOPEN" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\coppercraft.exe"'
  ${EndIf}
!macroend

Function .onInstSuccess
  !insertmacro Reopen
FunctionEnd

Function .onInstFailed
  !insertmacro Reopen
FunctionEnd

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

; Gives a program that may be running another name, old-<$1>.exe. The error flag says it could not.
!macro MoveAside NAME
  StrCpy $1 0
  ${Do}
    Delete "$INSTDIR\old-$1.exe"
    ClearErrors
    ${IfNot} ${FileExists} "$INSTDIR\${NAME}"
      ${Break}
    ${EndIf}
    Rename "$INSTDIR\${NAME}" "$INSTDIR\old-$1.exe"
    ${IfNot} ${Errors}
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    Sleep 200 ; a virus scanner may be reading it
  ${LoopUntil} $1 > 20
!macroend

; Those still running stay until the next update.
!macro DeleteOld
  ${ForEach} $1 0 20 + 1
    Delete "$INSTDIR\old-$1.exe"
  ${Next}
!macroend

Section "CopperCraft"
  SetOutPath "$INSTDIR"
  ; The new program comes in beside the old one, which then makes way under another name: Windows allows
  ; that even while it runs, so an update (/S) needs no window or command line to close. A full disk
  ; leaves the old one as it was.
  ClearErrors
  File "/oname=coppercraft.new" "${BINARIES}/coppercraft.exe"
  ${If} ${Errors}
    Goto failed
  ${EndIf}
  !insertmacro MoveAside "coppercraft.exe"
  Rename "$INSTDIR\coppercraft.new" "$INSTDIR\coppercraft.exe"
  ${If} ${Errors}
    Rename "$INSTDIR\old-$1.exe" "$INSTDIR\coppercraft.exe"
    failed:
    Delete "$INSTDIR\coppercraft.new"
    MessageBox MB_OK|MB_ICONSTOP "CopperCraft could not be written to $INSTDIR." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  !insertmacro MoveAside "coppercraft-cli.exe"
  !insertmacro DeleteOld
  ; The app is also the command line when started by this name: a second name for the same file, or a copy where the
  ; disk has no hard links.
  System::Call 'kernel32::CreateHardLinkW(w "$INSTDIR\coppercraft-cli.exe", w "$INSTDIR\coppercraft.exe", p 0) i .r0'
  ${If} $0 = 0
    CopyFiles /SILENT "$INSTDIR\coppercraft.exe" "$INSTDIR\coppercraft-cli.exe"
  ${EndIf}
  File /oname=CopperCraft.ico "${ICON}"
  File "${LICENCES}/LICENSE.txt"
  File "${LICENCES}/COPYRIGHT.txt"
  File "${LICENCES}/THIRD-PARTY.txt"
  CreateShortcut "$SMPROGRAMS\CopperCraft.lnk" "$INSTDIR\coppercraft.exe" "" "$INSTDIR\CopperCraft.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CopperCraft" "DisplayName" "${NAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CopperCraft" "DisplayIcon" "$INSTDIR\CopperCraft.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CopperCraft" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CopperCraft" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
SectionEnd

Section "Uninstall"
  SetRegView 64
  Delete "$SMPROGRAMS\CopperCraft.lnk"
  Delete "$INSTDIR\coppercraft.exe"
  Delete "$INSTDIR\coppercraft-cli.exe"
  !insertmacro DeleteOld
  Delete "$INSTDIR\CopperCraft.ico"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\COPYRIGHT.txt"
  Delete "$INSTDIR\THIRD-PARTY.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  RMDir /r "$LOCALAPPDATA\CopperCraft\Updates"
  RMDir "$LOCALAPPDATA\CopperCraft"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CopperCraft"
SectionEnd
