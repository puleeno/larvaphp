; LarvaPHP Web Control Panel Installer
; NSIS script for Windows installation with service setup

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "LogicLib.nsh"

; ------------------------------------------------------------
; General settings
; ------------------------------------------------------------
Name "LarvaPHP Web Server"
OutFile "larva-php-setup.exe"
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
    ; Stop the services first: Windows locks the image file of a running
    ; executable, so the File copies below would fail otherwise. The service
    ; sections re-register (and start) them afterwards.
    ExecWait 'net stop "LarvaPHP Panel"'
    ExecWait 'net stop "LarvaPHP"'

    SetOutPath "$INSTDIR"
    File "larva-php-panel.exe"
    File "larva-php.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    
    ; Create data directory
    CreateDirectory "$INSTDIR\data"
    CreateDirectory "$INSTDIR\logs"
    CreateDirectory "$INSTDIR\config"

    ; Default web root for the main server service (created only once so an
    ; upgrade never overwrites an existing site)
    CreateDirectory "$INSTDIR\sites\default"
    IfFileExists "$INSTDIR\sites\default\index.php" default_index_done
    FileOpen $0 "$INSTDIR\sites\default\index.php" w
    FileWrite $0 '<?php phpinfo(); ?>'
    FileClose $0
default_index_done:
    
    ; Add to PATH (user can add manually via System Properties)
    ; ExecWait 'setx PATH "%PATH%;$INSTDIR" /M'
    
    ; Create registry uninstall info
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayName" "LarvaPHP Web Server"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "UninstallString" `"$INSTDIR\uninstall.exe"`
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayVersion" "1.15.0"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "Publisher" "LarvaPHP"
SectionEnd

Section "Windows Service: LarvaPHP Panel" SecService
    IfFileExists "$INSTDIR\larva-php-panel.exe" service_panel_ready
    MessageBox MB_ICONSTOP "LarvaPHP Panel is not installed. Install the 'LarvaPHP Panel' component first."
    Abort
service_panel_ready:
    ; Registration is delegated to the binary itself: it rewrites any
    ; previous (possibly broken) entry in place, sets the description and
    ; restart-on-failure actions, creates the data directory and starts the
    ; service - and verifies it stays running before reporting success.
    ExecWait '"$INSTDIR\larva-php-panel.exe" service install' $0
    ${If} $0 != 0
        MessageBox MB_ICONSTOP "LarvaPHP Panel service could not be installed or started (error $0).$\r$\nCheck that $INSTDIR\larva-php-panel.exe exists and that port 9000 is free; details are in $INSTDIR\logs\."
        Abort
    ${EndIf}
SectionEnd

Section "Windows Service: LarvaPHP (main)" SecMainService
    IfFileExists "$INSTDIR\larva-php.exe" service_main_ready
    MessageBox MB_ICONSTOP "LarvaPHP main binary is not installed. Install the 'LarvaPHP Panel' component first."
    Abort
service_main_ready:
    ; Same delegation as the panel section: the binary registers itself
    ; (ImagePath, --root web root on port 80, restart-on-failure) and
    ; verifies the service actually stays running.
    ExecWait '"$INSTDIR\larva-php.exe" service install' $0
    ${If} $0 != 0
        MessageBox MB_ICONSTOP "LarvaPHP service could not be installed or started (error $0).$\r$\nCheck that $INSTDIR\larva-php.exe exists, that $INSTDIR\sites\default is present and that port 80 is free; details are in $INSTDIR\logs\."
        Abort
    ${EndIf}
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
    CreateShortCut "$SMPROGRAMS\LarvaPHP\LarvaPHP.lnk" "$INSTDIR\larva-php.exe"
    CreateShortCut "$SMPROGRAMS\LarvaPHP\Uninstall LarvaPHP.lnk" "$INSTDIR\uninstall.exe"
SectionEnd

; ------------------------------------------------------------
; Uninstaller sections
; ------------------------------------------------------------
Section Uninstall
    ; Stop and remove Windows services via the binaries themselves (the
    ; binary must still exist at this point; files are deleted below).
    IfFileExists "$INSTDIR\larva-php.exe" 0 uninstall_skip_main
        ExecWait '"$INSTDIR\larva-php.exe" service uninstall'
    uninstall_skip_main:
    IfFileExists "$INSTDIR\larva-php-panel.exe" 0 uninstall_skip_panel
        ExecWait '"$INSTDIR\larva-php-panel.exe" service uninstall'
    uninstall_skip_panel:
    
    ; Remove files
    Delete "$INSTDIR\larva-php-panel.exe"
    Delete "$INSTDIR\larva-php.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir /r "$INSTDIR\data"
    RMDir /r "$INSTDIR\logs"
    RMDir /r "$INSTDIR\config"
    RMDir /r "$INSTDIR\sites"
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
LangString DESC_SecMain ${LANG_ENGLISH} "LarvaPHP Web Server application (panel + main binary)"
LangString DESC_SecService ${LANG_ENGLISH} "Install LarvaPHP Panel as a Windows service (auto-start, port 9000)"
LangString DESC_SecMainService ${LANG_ENGLISH} "Install LarvaPHP main binary as a Windows service (auto-start)"
LangString DESC_SecMySQL ${LANG_ENGLISH} "Install MySQL Server via package manager"
LangString DESC_SecShortcuts ${LANG_ENGLISH} "Create Start Menu shortcuts"

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
!insertmacro MUI_DESCRIPTION_TEXT ${SecMain} $(DESC_SecMain)
!insertmacro MUI_DESCRIPTION_TEXT ${SecService} $(DESC_SecService)
!insertmacro MUI_DESCRIPTION_TEXT ${SecMainService} $(DESC_SecMainService)
!insertmacro MUI_DESCRIPTION_TEXT ${SecMySQL} $(DESC_SecMySQL)
!insertmacro MUI_DESCRIPTION_TEXT ${SecShortcuts} $(DESC_SecShortcuts)
!insertmacro MUI_FUNCTION_DESCRIPTION_END
