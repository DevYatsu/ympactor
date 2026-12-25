;===========================================================
; Ympactor installer for Windows
;
; Silent install: Ympactor-setup.exe /S [/DESKTOP=0|1] [/PATH=0|1] [/IPA=0|1] [/D=C:\folder]
; Without these options it keeps the choices of the previous install.
; The app updates itself with /S /UPDATE: that waits for it to quit, then starts it again.
;===========================================================

!define DISPLAYNAME "Ympactor"
!define APPEXE  "ympactor.exe"
!define CLIEXE  "plumesign.exe"
!define COMPANY "Samara"
!define PROGID  "Ympactor.ipa"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${DISPLAYNAME}"

; What versions up to 1.4.0 were called.
!define OLDNAME "PlumeImpactor"
!define OLDEXE  "plumeimpactor.exe"
!define OLD_UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLDNAME}"

!ifndef APPVERSION
    !error "APPVERSION must be defined when building the installer"
!endif

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

Name "${DISPLAYNAME}"
BrandingText "${DISPLAYNAME} ${APPVERSION}"
OutFile "installer.exe"

RequestExecutionLevel admin
InstallDir "$PROGRAMFILES64\${DISPLAYNAME}"
InstallDirRegKey HKLM "${UNINSTALL_KEY}" "InstallLocation"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WinMessages.nsh"

Var DesktopShortcut
Var AddToPath
Var AssociateIpa
Var IsUpdate
Var PreviousKey
Var StartMenuFolder
Var DesktopCheckbox
Var PathCheckbox
Var IpaCheckbox

;-----------------------------------------------------------
; Pages
;-----------------------------------------------------------
!define MUI_ABORTWARNING
!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "sidebar.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "sidebar.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "header.bmp"
!define MUI_HEADERIMAGE_BITMAP_STRETCH AspectFitHeight

!define MUI_STARTMENUPAGE_DEFAULTFOLDER "${DISPLAYNAME}"
!define MUI_STARTMENUPAGE_REGISTRY_ROOT HKLM
!define MUI_STARTMENUPAGE_REGISTRY_KEY "${UNINSTALL_KEY}"
!define MUI_STARTMENUPAGE_REGISTRY_VALUENAME "StartMenuFolder"

!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Run ${DISPLAYNAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION RunApp

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
Page custom OptionsPage OptionsPageLeave
!insertmacro MUI_PAGE_STARTMENU Application $StartMenuFolder
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"

;-----------------------------------------------------------
; Shared by the installer and the uninstaller
;-----------------------------------------------------------
; Through Explorer, because the installer runs as administrator: an app started from it
; would too, and Windows then blocks files dropped on it.
!macro StartApp
    ${If} ${FileExists} "$INSTDIR\${APPEXE}"
        Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APPEXE}"'
    ${Else}
        Exec '"$WINDIR\explorer.exe" "$INSTDIR\${OLDEXE}"'
    ${EndIf}
!macroend

!macro QuitIfRunning FILE
    StrCpy $1 0
    ; A program that is running cannot be opened for writing.
    ${Do}
        ${IfNot} ${FileExists} "${FILE}"
            ${ExitDo}
        ${EndIf}
        ClearErrors
        FileOpen $0 "${FILE}" a
        ${IfNot} ${Errors}
            FileClose $0
            ${ExitDo}
        ${EndIf}
        ${If} $IsUpdate == 1
            ${If} $1 < 60
                IntOp $1 $1 + 1
                Sleep 500
                ${Continue}
            ${EndIf}
            !insertmacro StartApp
        ${EndIf}
        ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${DISPLAYNAME} is running. Quit it from its icon in the notification area, then try again." /SD IDCANCEL IDCANCEL`
            SetErrorLevel 2
            Quit
        ${EndIf}
    ${Loop}
!macroend

!macro UpdatePath ACTION DIRECTORY
    InitPluginsDir
    File "/oname=$PLUGINSDIR\path.ps1" "path.ps1"
    nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\path.ps1" -Action ${ACTION} -Directory "${DIRECTORY}"'
    Pop $0
    ${If} $0 != 0
        DetailPrint "The PATH could not be updated."
    ${EndIf}
    ; Consoles opened from now on see the change.
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro AssociateExtension EXTENSION
    ReadRegStr $0 HKLM "Software\Classes\${EXTENSION}" ""
    ${If} $0 != "${PROGID}"
        WriteRegStr HKLM "Software\Classes\${EXTENSION}" "Ympactor_backup" "$0"
        WriteRegStr HKLM "Software\Classes\${EXTENSION}" "" "${PROGID}"
    ${EndIf}
    WriteRegStr HKLM "Software\Classes\${EXTENSION}\OpenWithProgids" "${PROGID}" ""
!macroend

!macro DissociateExtension EXTENSION
    ReadRegStr $0 HKLM "Software\Classes\${EXTENSION}" ""
    ${If} $0 == "${PROGID}"
        ReadRegStr $0 HKLM "Software\Classes\${EXTENSION}" "Ympactor_backup"
        ${If} $0 == ""
            DeleteRegValue HKLM "Software\Classes\${EXTENSION}" ""
        ${Else}
            WriteRegStr HKLM "Software\Classes\${EXTENSION}" "" "$0"
        ${EndIf}
    ${EndIf}
    DeleteRegValue HKLM "Software\Classes\${EXTENSION}" "Ympactor_backup"
    DeleteRegValue HKLM "Software\Classes\${EXTENSION}\OpenWithProgids" "${PROGID}"
    DeleteRegKey /ifempty HKLM "Software\Classes\${EXTENSION}\OpenWithProgids"
    DeleteRegKey /ifempty HKLM "Software\Classes\${EXTENSION}"
!macroend

!macro RemoveAssociations
    !insertmacro DissociateExtension ".ipa"
    !insertmacro DissociateExtension ".tipa"
    DeleteRegKey HKLM "Software\Classes\${PROGID}"
!macroend

!macro RefreshFileIcons
    ; SHCNE_ASSOCCHANGED
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; Version 1.0.0 made these for the user who ran the installer.
!macro RemoveOldShortcuts
    SetShellVarContext current
    Delete "$DESKTOP\${OLDNAME}.lnk"
    Delete "$SMPROGRAMS\${OLDNAME}\${OLDNAME}.lnk"
    RMDir  "$SMPROGRAMS\${OLDNAME}"
    SetShellVarContext all
!macroend

;-----------------------------------------------------------
; Installer
;-----------------------------------------------------------
!macro ReadOption VARIABLE NAME SWITCH DEFAULT
    StrCpy ${VARIABLE} ${DEFAULT}
    ClearErrors
    ReadRegDWORD $0 HKLM "$PreviousKey" "${NAME}"
    ${IfNot} ${Errors}
        StrCpy ${VARIABLE} $0
    ${EndIf}
    ClearErrors
    ${GetOptions} $R0 "${SWITCH}" $0
    ${IfNot} ${Errors}
        StrCpy ${VARIABLE} $0
    ${EndIf}
!macroend

Function .onInit
    SetShellVarContext all
    StrCpy $PreviousKey "${UNINSTALL_KEY}"
    ReadRegStr $0 HKLM "${UNINSTALL_KEY}" "InstallLocation"
    ReadRegStr $1 HKLM "${OLD_UNINSTALL_KEY}" "InstallLocation"
    ${If} $0 == ""
    ${AndIf} $1 != ""
        StrCpy $PreviousKey "${OLD_UNINSTALL_KEY}"
        ; Unless /D= chose another folder.
        ${If} $INSTDIR == "$PROGRAMFILES64\${DISPLAYNAME}"
            StrCpy $INSTDIR $1
        ${EndIf}
    ${EndIf}
    ${GetParameters} $R0
    !insertmacro ReadOption $DesktopShortcut "DesktopShortcut" "/DESKTOP=" 1
    !insertmacro ReadOption $AddToPath "AddToPath" "/PATH=" 0
    !insertmacro ReadOption $AssociateIpa "AssociateIpa" "/IPA=" 0
    ClearErrors
    ${GetOptions} $R0 "/UPDATE" $0
    ${IfNot} ${Errors}
        StrCpy $IsUpdate 1
    ${EndIf}
FunctionEnd

Function OptionsPage
    !insertmacro MUI_HEADER_TEXT "Installation Options" "Configure your ${DISPLAYNAME} installation"
    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    ${NSD_CreateGroupBox} 0 0 48% 36u "Create Desktop Shortcut"
    Pop $0
    ${NSD_CreateCheckbox} 8u 15u 43% 12u "${DISPLAYNAME}"
    Pop $DesktopCheckbox
    ${NSD_SetState} $DesktopCheckbox $DesktopShortcut

    ${NSD_CreateGroupBox} 52% 0 48% 36u "Update PATH Variable"
    Pop $0
    ${NSD_CreateCheckbox} 55% 15u 43% 12u "Add the plumesign command"
    Pop $PathCheckbox
    ${NSD_SetState} $PathCheckbox $AddToPath

    ${NSD_CreateGroupBox} 0 46u 100% 36u "Create Associations"
    Pop $0
    ${NSD_CreateCheckbox} 8u 61u 90% 12u "Open .ipa and .tipa files with ${DISPLAYNAME}"
    Pop $IpaCheckbox
    ${NSD_SetState} $IpaCheckbox $AssociateIpa

    nsDialogs::Show
FunctionEnd

Function OptionsPageLeave
    ${NSD_GetState} $DesktopCheckbox $DesktopShortcut
    ${NSD_GetState} $PathCheckbox $AddToPath
    ${NSD_GetState} $IpaCheckbox $AssociateIpa
FunctionEnd

Function RunApp
    !insertmacro StartApp
FunctionEnd

Section "Install"
    SetShellVarContext all

    ReadRegStr $R1 HKLM "$PreviousKey" "InstallLocation"
    ReadRegDWORD $R2 HKLM "$PreviousKey" "AddToPath"
    ${If} $R1 != ""
        !insertmacro QuitIfRunning "$R1\${OLDEXE}"
        !insertmacro QuitIfRunning "$R1\${APPEXE}"
        !insertmacro QuitIfRunning "$R1\${CLIEXE}"
    ${EndIf}
    !insertmacro QuitIfRunning "$INSTDIR\${APPEXE}"
    !insertmacro QuitIfRunning "$INSTDIR\${CLIEXE}"

    ; Clears what the previous version set up; what is still wanted is made again below.
    ${If} $R1 != ""
        DetailPrint "Removing the previous version"
        ReadRegStr $R3 HKLM "$PreviousKey" "StartMenuFolder"
        ${If} $R3 != ""
            ${If} ${Silent}
                StrCpy $StartMenuFolder $R3
            ${EndIf}
            Delete "$SMPROGRAMS\$R3\${DISPLAYNAME}.lnk"
            RMDir "$SMPROGRAMS\$R3"
        ${EndIf}
        Delete "$DESKTOP\${DISPLAYNAME}.lnk"
        !insertmacro RemoveOldShortcuts
        !insertmacro RemoveAssociations
        ${If} $R2 == 1
            !insertmacro UpdatePath remove "$R1"
        ${EndIf}
        Delete "$R1\${OLDEXE}"
        ${If} $R1 != $INSTDIR
            Delete "$R1\${APPEXE}"
            Delete "$R1\${CLIEXE}"
            Delete "$R1\Uninstall.exe"
            RMDir "$R1"
        ${EndIf}
    ${EndIf}

    SetOutPath "$INSTDIR"
    ClearErrors
    File "${APPEXE}"
    File "${CLIEXE}"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    ${If} ${Errors}
        MessageBox MB_OK|MB_ICONSTOP "${DISPLAYNAME} could not be copied to $INSTDIR." /SD IDOK
        SetErrorLevel 3
        Quit
    ${EndIf}

    WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "${DISPLAYNAME}"
    WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${APPVERSION}"
    WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APPEXE}"
    WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "${COMPANY}"
    WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKLM "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "DesktopShortcut" $DesktopShortcut
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "AddToPath" $AddToPath
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "AssociateIpa" $AssociateIpa
    SectionGetSize 0 $0
    WriteRegDWORD HKLM "${UNINSTALL_KEY}" "EstimatedSize" $0

    ${If} $PreviousKey == "${OLD_UNINSTALL_KEY}"
        DeleteRegKey HKLM "${OLD_UNINSTALL_KEY}"
    ${EndIf}

    ; Otherwise the uninstaller would remove the folder of an earlier install.
    DeleteRegValue HKLM "${UNINSTALL_KEY}" "StartMenuFolder"
    !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
        CreateDirectory "$SMPROGRAMS\$StartMenuFolder"
        CreateShortcut "$SMPROGRAMS\$StartMenuFolder\${DISPLAYNAME}.lnk" "$INSTDIR\${APPEXE}"
    !insertmacro MUI_STARTMENU_WRITE_END

    ${If} $DesktopShortcut == 1
        CreateShortcut "$DESKTOP\${DISPLAYNAME}.lnk" "$INSTDIR\${APPEXE}"
    ${EndIf}

    ${If} $AddToPath == 1
        !insertmacro UpdatePath add "$INSTDIR"
    ${EndIf}

    ${If} $AssociateIpa == 1
        WriteRegStr HKLM "Software\Classes\${PROGID}" "" "iOS App"
        WriteRegStr HKLM "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\${APPEXE},0"
        WriteRegStr HKLM "Software\Classes\${PROGID}\shell\open\command" "" '"$INSTDIR\${APPEXE}" "%1"'
        !insertmacro AssociateExtension ".ipa"
        !insertmacro AssociateExtension ".tipa"
    ${EndIf}
    !insertmacro RefreshFileIcons

    ${If} $IsUpdate == 1
        !insertmacro StartApp
    ${EndIf}
SectionEnd

;-----------------------------------------------------------
; Uninstaller
;-----------------------------------------------------------
Section "Uninstall"
    SetShellVarContext all
    !insertmacro QuitIfRunning "$INSTDIR\${APPEXE}"
    !insertmacro QuitIfRunning "$INSTDIR\${CLIEXE}"

    ReadRegStr $StartMenuFolder HKLM "${UNINSTALL_KEY}" "StartMenuFolder"
    ${If} $StartMenuFolder != ""
        Delete "$SMPROGRAMS\$StartMenuFolder\${DISPLAYNAME}.lnk"
        RMDir "$SMPROGRAMS\$StartMenuFolder"
    ${EndIf}
    Delete "$DESKTOP\${DISPLAYNAME}.lnk"

    ReadRegDWORD $0 HKLM "${UNINSTALL_KEY}" "AddToPath"
    ${If} $0 == 1
        !insertmacro UpdatePath remove "$INSTDIR"
    ${EndIf}
    !insertmacro RemoveAssociations
    !insertmacro RefreshFileIcons

    Delete "$INSTDIR\${APPEXE}"
    Delete "$INSTDIR\${CLIEXE}"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"

    DeleteRegKey HKLM "${UNINSTALL_KEY}"
SectionEnd
