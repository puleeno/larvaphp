; LarvaPHP Web Control Panel Installer
; NSIS script for Windows installation with service setup

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

; ------------------------------------------------------------
; General settings
; ------------------------------------------------------------
Name "LarvaPHP Web Control Panel"
OutFile "larva-php-panel-setup.exe"
InstallDir "$PROGRAMFILES64\LarvaPHP"
RequestExecutionLevel admin

; ------------------------------------------------------------
; Interface settings
; ------------------------------------------------------------
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"

; ------------------------------------------------------------
; Installer sections
; ------------------------------------------------------------
Section "LarvaPHP Panel" SecMain
    SetOutPath "$INSTDIR"
    File "larva-php-panel.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    
    ; Create data directory
    CreateDirectory "$INSTDIR\data"
    CreateDirectory "$INSTDIR\logs"
    CreateDirectory "$INSTDIR\config"
    
    ; Add to PATH (user can add manually via System Properties)
    ; ExecWait 'setx PATH "%PATH%;$INSTDIR" /M'
    
    ; Create registry uninstall info
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayName" "LarvaPHP Web Control Panel"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "UninstallString" `"$INSTDIR\uninstall.exe"`
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayVersion" "1.15.0"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "Publisher" "LarvaPHP"
SectionEnd

Section "Windows Service: LarvaPHP Panel" SecService
    ; Create Windows service for the panel using sc.exe (built into Windows)
    ExecWait 'sc.exe create "LarvaPHP Panel" binPath= `"$INSTDIR\larva-php-panel.exe --addr 0.0.0.0:9000 --db $INSTDIR\data\larva-panel.db"` start= auto DisplayName= "LarvaPHP Web Control Panel"'
    ExecWait 'sc.exe description "LarvaPHP Panel" "LarvaPHP v2 Web Control Panel - CyberPanel/OpenLiteSpeed style GUI"'
    ExecWait 'sc.exe failure "LarvaPHP Panel" actions= restart/5000/restart/5000/restart/5000 reset= 86400'
    ; Start the service
    ExecWait 'net start "LarvaPHP Panel"'
SectionEnd

Section "MySQL Server" SecMySQL
    ; Install MySQL via winget if available
    ${If} ${FileExists} "$SYSDIR\winget.exe"
        ExecWait 'winget install MySQL.MySQL --silent --accept-package-agreements --accept-source-agreements'
    ${ElseIf} ${FileExists} "$PROGRAMFILES64\Chocolatey\bin\choco.exe"
        ExecWait '"$PROGRAMFILES64\Chocolatey\bin\choco.exe" install mysql -y'
    ${Else}
        DetailPrint "MySQL package manager not found. MySQL must be installed manually."
    ${EndIf}
    
    ; Set up MySQL as a Windows service
    ExecWait 'sc.exe config "MySQL80" start= auto'
    ExecWait 'net start "MySQL80"'
SectionEnd

Section "Start Menu Shortcuts" SecShortcuts
    CreateDirectory "$SMPROGRAMS\LarvaPHP"
    CreateShortCut "$SMPROGRAMS\LarvaPHP\LarvaPHP Panel.lnk" "$INSTDIR\larva-php-panel.exe"
    CreateShortCut "$SMPROGRAMS\LarvaPHP\Uninstall LarvaPHP.lnk" "$INSTDIR\uninstall.exe"
SectionEnd

; ------------------------------------------------------------
; Uninstaller sections
; ------------------------------------------------------------
Section Uninstall
    ; Stop and remove Windows service
    ExecWait 'net stop "LarvaPHP Panel"'
    ExecWait 'sc.exe delete "LarvaPHP Panel"'
    
    ; Remove files
    Delete "$INSTDIR\larva-php-panel.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir /r "$INSTDIR\data"
    RMDir /r "$INSTDIR\logs"
    RMDir /r "$INSTDIR\config"
    RMDir "$INSTDIR"
    
    ; Remove Start Menu shortcuts
    Delete "$SMPROGRAMS\LarvaPHP\LarvaPHP Panel.lnk"
    Delete "$SMPROGRAMS\LarvaPHP\Uninstall LarvaPHP.lnk"
    RMDir "$SMPROGRAMS\LarvaPHP"
    
    ; Remove registry
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP"
SectionEnd

; ------------------------------------------------------------
; Custom messages
; ------------------------------------------------------------
LangString DESC_SecMain ${LANG_ENGLISH} "LarvaPHP Web Control Panel application"
LangString DESC_SecService ${LANG_ENGLISH} "Install LarvaPHP Panel as a Windows service (auto-start)"
LangString DESC_SecMySQL ${LANG_ENGLISH} "Install MySQL Server via package manager"
LangString DESC_SecShortcuts ${LANG_ENGLISH} "Create Start Menu shortcuts"

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
!insertmacro MUI_DESCRIPTION_TEXT ${SecMain} $(DESC_SecMain)
!insertmacro MUI_DESCRIPTION_TEXT ${SecService} $(DESC_SecService)
!insertmacro MUI_DESCRIPTION_TEXT ${SecMySQL} $(DESC_SecMySQL)
!insertmacro MUI_DESCRIPTION_TEXT ${SecShortcuts} $(DESC_SecShortcuts)
!insertmacro MUI_FUNCTION_DESCRIPTION_END
