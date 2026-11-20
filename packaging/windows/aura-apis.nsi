Unicode true
Name "AURA APIS"
OutFile "${SETUP_FILE}"
InstallDir "$LOCALAPPDATA\Programs\AURA APIS"
InstallDirRegKey HKCU "Software\AURA APIS" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"

!define PRODUCT_KEY "Software\AURA APIS"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AURA APIS"
!define MUI_FINISHPAGE_RUN "$INSTDIR\AURA-APIS.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "AURA APIS requires 64-bit Windows."
        Abort
    ${EndIf}
    SetShellVarContext current
FunctionEnd

Function un.onInit
    SetShellVarContext current
FunctionEnd

Section "AURA APIS"
    SetOutPath "$INSTDIR"
    File "${PAYLOAD_DIR}\AURA-APIS.exe"
    File "${PAYLOAD_DIR}\README.txt"
    File "${PAYLOAD_DIR}\JetBrainsMono-OFL.txt"
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    CreateShortCut "$SMPROGRAMS\AURA APIS.lnk" "$INSTDIR\AURA-APIS.exe"
    WriteRegStr HKCU "${PRODUCT_KEY}" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "AURA APIS"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\AURA-APIS.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    Delete "$SMPROGRAMS\AURA APIS.lnk"
    Delete "$INSTDIR\AURA-APIS.exe"
    Delete "$INSTDIR\README.txt"
    Delete "$INSTDIR\JetBrainsMono-OFL.txt"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    DeleteRegKey HKCU "${PRODUCT_KEY}"
SectionEnd
