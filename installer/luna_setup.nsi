Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "WordFunc.nsh"
!include "nsDialogs.nsh"
!include "x64.nsh"

!define TITLE "Luna Interactive Browser"
!define PUBLISHER "Luna"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\LunaInteractiveBrowser"
!define CLIENT "Software\Clients\StartMenuInternet\LunaInteractiveBrowser"
!define PROGID "Software\Classes\LunaBrowserURL"
!define WEBVIEW "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${TITLE}"
BrandingText "${TITLE}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\LunaBrowser"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${TITLE}"
VIAddVersionKey "FileDescription" "Luna Interactive Browser Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "Copyright Luna contributors"
!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_ABORTWARNING

Var setupMutex
Var existing
Var relaunch
Var purgeCheckbox
Var purgeData

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipUpgradeDirectory
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
UninstPage custom un.DataPage un.DataPageLeave
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro SetupLock
    System::Call 'kernel32::SetLastError(i 0)'
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\LunaInteractiveBrowser.Setup") p .r0 ?e'
    Pop $1
    ${If} $0 == 0
    ${OrIf} $1 == 183
        MessageBox MB_ICONSTOP "Another Luna setup or uninstall is already running." /SD IDOK
        SetErrorLevel 1618
        Quit
    ${EndIf}
    StrCpy $setupMutex $0
!macroend

Function .onInit
    !insertmacro SetupLock
    SetShellVarContext current
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP "Luna requires 64-bit Windows." /SD IDOK
        SetErrorLevel 1
        Quit
    ${EndIf}
    ReadRegStr $existing HKCU "${ARP}" "InstallLocation"
    ${If} $existing != ""
        StrCpy $INSTDIR "$existing"
        ReadRegStr $0 HKCU "${ARP}" "DisplayVersion"
        ${VersionCompare} "$0" "${VERSION}" $1
        ${If} $1 == 1
            MessageBox MB_ICONSTOP "A newer Luna version is already installed." /SD IDOK
            SetErrorLevel 1
            Quit
        ${EndIf}
    ${ElseIf} $INSTDIR == ""
        StrCpy $INSTDIR "$LOCALAPPDATA\Programs\LunaBrowser"
    ${EndIf}
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/RELAUNCH" $relaunch
    ${If} ${Errors}
        StrCpy $relaunch 0
    ${Else}
        StrCpy $relaunch 1
    ${EndIf}
FunctionEnd

Function SkipUpgradeDirectory
    ${If} $existing != ""
        Abort
    ${EndIf}
FunctionEnd

Function StopInstall
    SetErrorLevel 1
    Quit
FunctionEnd

Section "Luna Interactive Browser" Required
    SectionIn RO
    System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR", i ${NSIS_MAX_STRLEN}, w .r0, p 0) i .r1'
    ${If} $INSTDIR == ""
    ${OrIf} $1 <= 3
    ${OrIf} $1 >= ${NSIS_MAX_STRLEN}
        MessageBox MB_ICONSTOP "Choose a valid installation directory." /SD IDOK
        SetErrorLevel 3
        Quit
    ${EndIf}
    StrCpy $INSTDIR $0
    StrCpy $0 "$LOCALAPPDATA\Luna\"
    StrLen $1 $0
    StrCpy $2 "$INSTDIR\" $1
    ${If} $0 == $2
        MessageBox MB_ICONSTOP "Choose a directory outside Luna's browsing data." /SD IDOK
        Call StopInstall
    ${EndIf}
    ${If} $existing == ""
        ${If} ${FileExists} "$INSTDIR\LunaBrowser.exe"
        ${OrIf} ${FileExists} "$INSTDIR\uninstall.exe"
            MessageBox MB_ICONSTOP "Choose a directory without another browser or uninstaller executable." /SD IDOK
            Call StopInstall
        ${EndIf}
    ${EndIf}

    ReadRegStr $0 HKLM "${WEBVIEW}" "pv"
    ReadRegStr $1 HKCU "${WEBVIEW}" "pv"
    ${If} $0 == "0.0.0.0"
        StrCpy $0 ""
    ${EndIf}
    ${If} $1 == "0.0.0.0"
        StrCpy $1 ""
    ${EndIf}
    ${If} $0 == ""
    ${AndIf} $1 == ""
        InitPluginsDir
        File /oname=$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe "${WEBVIEW_BOOTSTRAPPER}"
        ExecWait '"$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $0
        ${If} $0 != 0
            MessageBox MB_ICONSTOP "Microsoft Edge WebView2 Runtime could not be installed." /SD IDOK
            Call StopInstall
        ${EndIf}
    ${EndIf}

    ${If} ${FileExists} "$INSTDIR\LunaBrowser.exe"
        ClearErrors
        ExecWait '"$INSTDIR\LunaBrowser.exe" --setup-close' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
            MessageBox MB_ICONSTOP "Close Luna before continuing the installation." /SD IDOK
            Call StopInstall
        ${EndIf}
    ${EndIf}
    SetOutPath "$INSTDIR"
    File /oname=LunaBrowser.exe.new "${APP_EXE}"
    System::Call 'kernel32::MoveFileExW(w "$INSTDIR\LunaBrowser.exe.new", w "$INSTDIR\LunaBrowser.exe", i 9) i .r0'
    ${If} $0 == 0
        Delete "$INSTDIR\LunaBrowser.exe.new"
        MessageBox MB_ICONSTOP "Luna's executable could not be replaced." /SD IDOK
        Call StopInstall
    ${EndIf}
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${TITLE}.lnk" "$INSTDIR\LunaBrowser.exe"

    WriteRegStr HKCU "${ARP}" "DisplayName" "${TITLE}"
    WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${ARP}" "Publisher" "${PUBLISHER}"
    WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\LunaBrowser.exe,0"
    WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${ARP}" "NoModify" 1
    WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
    WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${INSTALL_KIB}

    WriteRegStr HKCU "${CLIENT}" "" "${TITLE}"
    WriteRegStr HKCU "${CLIENT}\DefaultIcon" "" "$INSTDIR\LunaBrowser.exe,0"
    WriteRegStr HKCU "${CLIENT}\shell\open\command" "" '"$INSTDIR\LunaBrowser.exe"'
    WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationName" "${TITLE}"
    WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationDescription" "Luna web browser"
    WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationIcon" "$INSTDIR\LunaBrowser.exe,0"
    WriteRegStr HKCU "${CLIENT}\Capabilities\URLAssociations" "http" "LunaBrowserURL"
    WriteRegStr HKCU "${CLIENT}\Capabilities\URLAssociations" "https" "LunaBrowserURL"
    WriteRegStr HKCU "Software\RegisteredApplications" "LunaInteractiveBrowser" "${CLIENT}\Capabilities"
    WriteRegStr HKCU "${PROGID}" "" "Luna Browser URL"
    WriteRegStr HKCU "${PROGID}" "URL Protocol" ""
    WriteRegStr HKCU "${PROGID}\DefaultIcon" "" "$INSTDIR\LunaBrowser.exe,0"
    WriteRegStr HKCU "${PROGID}\shell\open\command" "" '"$INSTDIR\LunaBrowser.exe" "%1"'
SectionEnd

Section /o "Desktop shortcut"
    CreateShortcut "$DESKTOP\${TITLE}.lnk" "$INSTDIR\LunaBrowser.exe"
SectionEnd

Function .onInstSuccess
    System::Call 'kernel32::CloseHandle(p $setupMutex)'
    ${If} $relaunch == 1
        Exec '"$INSTDIR\LunaBrowser.exe"'
    ${EndIf}
FunctionEnd

Function un.onInit
    !insertmacro SetupLock
    SetShellVarContext current
    StrCpy $purgeData 0
    ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
    ${If} $0 == ""
    ${OrIf} $0 != $INSTDIR
        MessageBox MB_ICONSTOP "This uninstaller does not match the registered Luna installation." /SD IDOK
        SetErrorLevel 1
        Quit
    ${EndIf}
FunctionEnd

Function un.DataPage
    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}
    ${NSD_CreateLabel} 0 0 100% 22u "Remove Luna Interactive Browser from this computer."
    Pop $0
    ${NSD_CreateCheckbox} 0 28u 100% 24u "Also delete browsing data, user profiles, and settings"
    Pop $purgeCheckbox
    ${NSD_Uncheck} $purgeCheckbox
    nsDialogs::Show
FunctionEnd

Function un.DataPageLeave
    ${NSD_GetState} $purgeCheckbox $purgeData
FunctionEnd

Section "Uninstall"
    ${If} ${FileExists} "$INSTDIR\LunaBrowser.exe"
        ClearErrors
        ExecWait '"$INSTDIR\LunaBrowser.exe" --setup-close' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
            MessageBox MB_ICONSTOP "Close Luna before continuing the uninstall." /SD IDOK
            SetErrorLevel 1
            Quit
        ${EndIf}
        ${If} $purgeData == ${BST_CHECKED}
            ClearErrors
            ExecWait '"$INSTDIR\LunaBrowser.exe" --setup-delete-data' $0
            ${If} ${Errors}
            ${OrIf} $0 != 0
                MessageBox MB_ICONSTOP "Luna's browsing data could not be completely removed." /SD IDOK
                SetErrorLevel 1
                Quit
            ${EndIf}
        ${EndIf}
    ${EndIf}
    ClearErrors
    Delete "$INSTDIR\LunaBrowser.exe"
    ${If} ${Errors}
        MessageBox MB_ICONSTOP "Luna's executable is still in use." /SD IDOK
        SetErrorLevel 1
        Quit
    ${EndIf}
    Delete "$INSTDIR\LunaBrowser.exe.new"
    Delete "$SMPROGRAMS\${TITLE}.lnk"
    Delete "$DESKTOP\${TITLE}.lnk"
    DeleteRegValue HKCU "Software\RegisteredApplications" "LunaInteractiveBrowser"
    DeleteRegKey HKCU "${PROGID}"
    DeleteRegKey HKCU "${CLIENT}"
    DeleteRegKey HKCU "${ARP}"
    Delete "$INSTDIR\uninstall.exe"
    SetOutPath "$TEMP"
    RMDir "$INSTDIR"
SectionEnd
