; LarvaPHP Web Server Installer
; Component-based NSIS script: required core + selectable PHP embed
; runtimes (one component per version) + optional services/extras.
;
; Activation rule: sections run in declaration order, so when several PHP
; components are selected the LAST one declared (8.4) becomes the active
; runtime. See installer/README.md for staging the build inputs.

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
; Make <VER> the active PHP runtime.
;
; The embedded shim resolves php8.dll from the executable's directory
; (that is also where the OS loader looks for the import table), so the
; version's top-level DLLs - php8.dll plus the extension dependencies
; (icu*, libssl, ...) - are copied next to the binaries. Extensions are
; loaded from the version folder via an absolute extension_dir, and
; php.active records the choice for the panel's dependency check.
; ------------------------------------------------------------
!macro ActivatePhpVersion VER
    DetailPrint "Activating PHP ${VER} as the active runtime"
    SetOutPath "$INSTDIR"
    ; copy /y handles wildcards and overwrites in one call
    ExecWait 'cmd.exe /c copy /y "$INSTDIR\php\${VER}\*.dll" "$INSTDIR" >nul'
    ExecWait 'cmd.exe /c copy /y "$INSTDIR\php\${VER}\php.ini" "$INSTDIR\php.ini" >nul'
    WriteINIStr "$INSTDIR\php.ini" "PHP" "extension_dir" "$INSTDIR\php\${VER}\ext"
    FileOpen $0 "$INSTDIR\php.active" w
    FileWrite $0 "${VER}"
    FileClose $0
!macroend

; ------------------------------------------------------------
; Installer sections
; ------------------------------------------------------------
Section "LarvaPHP Core" SecCore
    ; Required: everything else layers on top of the binaries.
    SectionIn RO

    ; Stop the services first: Windows locks the image file of a running
    ; executable, so the File copies below would fail otherwise. The
    ; service sections re-register (and start) them afterwards.
    ExecWait 'net stop "LarvaPHP Panel"'
    ExecWait 'net stop "LarvaPHP"'

    SetOutPath "$INSTDIR"
    File "larva-php-panel.exe"
    File "larva-php.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Keep a copy of the component installer next to the binaries so the
    ; panel's launch-time dependency check can re-invoke it (the repair
    ; invitation) without needing the original download. Guard against
    ; self-copy when the setup is re-run from $INSTDIR itself.
    ${If} $EXEPATH != "$INSTDIR\larva-php-setup.exe"
        CopyFiles /SILENT "$EXEPATH" "$INSTDIR\larva-php-setup.exe"
    ${EndIf}

    ; VC++ 2015-2022 runtime, carried offline: php8.dll links against
    ; VCRUNTIME140.dll and a clean machine does not have it.
    SetOutPath "$INSTDIR\redist"
    File /nonfatal "redist\vc_redist.x64.exe"
    IfFileExists "$INSTDIR\redist\vc_redist.x64.exe" 0 vc_redist_done
        DetailPrint "Installing Microsoft Visual C++ runtime..."
        ExecWait '"$INSTDIR\redist\vc_redist.x64.exe" /install /quiet /norestart'
    vc_redist_done:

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

    ; Create registry uninstall info
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayName" "LarvaPHP Web Server"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "UninstallString" `"$INSTDIR\uninstall.exe"`
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "DisplayVersion" "1.15.0"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\LarvaPHP" "Publisher" "LarvaPHP"
SectionEnd

; ------------------------------------------------------------
; PHP embed components - one per bundled version. The payload must
; be staged before compiling (see installer/README.md); makensis
; fails loudly if a bundle is missing, so a component can never ship
; empty. NSIS has no compile-time file-exists directive to guard
; this with.
; ------------------------------------------------------------
Section "PHP 8.3 embed (NTS x64)" SecPhp83
    SetOutPath "$INSTDIR\php\8.3"
    File /r "php\8.3\*.*"
    !insertmacro ActivatePhpVersion 8.3
SectionEnd

Section "PHP 8.4 embed (NTS x64)" SecPhp84
    SetOutPath "$INSTDIR\php\8.4"
    File /r "php\8.4\*.*"
    !insertmacro ActivatePhpVersion 8.4
SectionEnd

Section "Windows Service: LarvaPHP Panel" SecService
    IfFileExists "$INSTDIR\larva-php-panel.exe" service_panel_ready
    MessageBox MB_ICONSTOP "LarvaPHP Panel is not installed. Install the 'LarvaPHP Core' component first."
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
    MessageBox MB_ICONSTOP "LarvaPHP main binary is not installed. Install the 'LarvaPHP Core' component first."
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
    Delete "$INSTDIR\larva-php-setup.exe"
    Delete "$INSTDIR\uninstall.exe"

    ; PHP runtime layout: version folders, the active copies in the app
    ; directory (php8.dll, php.ini, php.active and the extension
    ; dependency DLLs activated from the version folder) and the redist.
    RMDir /r "$INSTDIR\php"
    RMDir /r "$INSTDIR\redist"
    Delete "$INSTDIR\php.ini"
    Delete "$INSTDIR\php.active"
    Delete "$INSTDIR\php8.dll"
    Delete "$INSTDIR\*.dll"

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
LangString DESC_SecCore ${LANG_ENGLISH} "LarvaPHP binaries, Microsoft Visual C++ runtime, default site and directories (required)"
LangString DESC_SecService ${LANG_ENGLISH} "Install LarvaPHP Panel as a Windows service (auto-start, port 9000)"
LangString DESC_SecMainService ${LANG_ENGLISH} "Install LarvaPHP main binary as a Windows service (auto-start)"
LangString DESC_SecPhp83 ${LANG_ENGLISH} "PHP 8.3 embed runtime (NTS x64) in \$INSTDIR\php\8.3. Select only this to run PHP 8.3."
LangString DESC_SecPhp84 ${LANG_ENGLISH} "PHP 8.4 embed runtime (NTS x64) in \$INSTDIR\php\8.4. With several PHP components selected, the last one in this list becomes active."
LangString DESC_SecMySQL ${LANG_ENGLISH} "Install MySQL Server via package manager"
LangString DESC_SecShortcuts ${LANG_ENGLISH} "Create Start Menu shortcuts"

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
!insertmacro MUI_DESCRIPTION_TEXT ${SecCore} $(DESC_SecCore)
!insertmacro MUI_DESCRIPTION_TEXT ${SecPhp83} $(DESC_SecPhp83)
!insertmacro MUI_DESCRIPTION_TEXT ${SecPhp84} $(DESC_SecPhp84)
!insertmacro MUI_DESCRIPTION_TEXT ${SecService} $(DESC_SecService)
!insertmacro MUI_DESCRIPTION_TEXT ${SecMainService} $(DESC_SecMainService)
!insertmacro MUI_DESCRIPTION_TEXT ${SecMySQL} $(DESC_SecMySQL)
!insertmacro MUI_DESCRIPTION_TEXT ${SecShortcuts} $(DESC_SecShortcuts)
!insertmacro MUI_FUNCTION_DESCRIPTION_END
