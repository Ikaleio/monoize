Unicode true
RequestExecutionLevel user
Name "Monoize"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Monoize"
SetCompressor /SOLID lzma
Icon "..\..\..\frontend\public\monoize.ico"
UninstallIcon "..\..\..\frontend\public\monoize.ico"
VIProductVersion "${NUMERIC}"
VIAddVersionKey "ProductName" "Monoize"
VIAddVersionKey "CompanyName" "Ikaleio"
VIAddVersionKey "LegalCopyright" "Monoize contributors"
VIAddVersionKey "FileDescription" "Monoize Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include LogicLib.nsh
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Monoize"
!define WEBVIEW "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
Page instfiles
UninstallText "Monoize will close. If the bundled Lite manages your service, it will restore your coding client settings and remove its login service. Your configuration in your home folder will be kept."
UninstPage uninstConfirm
UninstPage instfiles

!macro fail reason
  MessageBox MB_ICONSTOP|MB_OK "${reason}" /SD IDOK
  SetErrorLevel 1
  Abort
!macroend

!macro lifecycle action
  InitPluginsDir
  File /oname=$PLUGINSDIR\lifecycle.ps1 "lifecycle.ps1"
  nsExec::ExecToStack '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$PLUGINSDIR\lifecycle.ps1" ${action} "$INSTDIR\." "$9"'
  Pop $0
  Pop $1
  DetailPrint "$1"
  ${If} $0 != 0
    !if "${action}" == "Install"
      ${IfNot} ${FileExists} "$9\*.old"
        RMDir /r "$9"
      ${EndIf}
    !endif
    !insertmacro fail "Monoize: ${action} failed ($0). $1"
  ${EndIf}
!macroend

Section
  SetShellVarContext current
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW}" "pv"
    ${If} $0 == ""
    ${OrIf} $0 == "0.0.0.0"
      !insertmacro fail "Install Microsoft Edge WebView2 Runtime (Evergreen Bootstrapper) from https://developer.microsoft.com/microsoft-edge/webview2/ and run Monoize Setup again."
    ${EndIf}
  ${EndIf}
  SetRegView 64
  SetOutPath "$INSTDIR"
  GetTempFileName $9 "$INSTDIR"
  Delete "$9"
  SetOutPath "$9"
  File "..\target\release\monoize-desktop.exe"
  File "..\..\..\target\release\monoize-lite.exe"
  WriteUninstaller "$9\Uninstall.exe"
  SetOutPath "$INSTDIR"
  !insertmacro lifecycle Install
  RMDir /r "$9"
  SetOutPath "$INSTDIR\Licenses"
  File "..\..\..\LICENSE"
  File "..\..\..\frontend\src\features\fonts\*-OFL.txt"
  SetOutPath "$INSTDIR"
  CreateShortcut "$SMPROGRAMS\Monoize.lnk" "$INSTDIR\monoize-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL}" DisplayName "Monoize"
  WriteRegStr HKCU "${UNINSTALL}" DisplayVersion "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" Publisher "Ikaleio"
  WriteRegStr HKCU "${UNINSTALL}" DisplayIcon "$INSTDIR\monoize-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" UninstallString '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" QuietUninstallString '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" NoModify 1
  WriteRegDWORD HKCU "${UNINSTALL}" NoRepair 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  !insertmacro lifecycle Remove
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "monoize-desktop"
  DeleteRegKey HKCU "${UNINSTALL}"
  Delete "$SMPROGRAMS\Monoize.lnk"
  Delete "$INSTDIR\monoize-desktop.exe"
  Delete "$INSTDIR\Licenses\LICENSE"
  Delete "$INSTDIR\Licenses\*-OFL.txt"
  RMDir "$INSTDIR\Licenses"
  RMDir /r "$INSTDIR\monoize-desktop.exe.WebView2"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
