!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

; Süvea Windows NSIS installer template (used by dx bundle).
; This file MUST stay UTF-8 with BOM so NSIS 3.x preserves "ü" and localized
; strings in the setup executable's VersionInfo, UI, registry, and shortcuts.

Name "Süvea"
OutFile "{{output_path}}"
Unicode true
InstallDir "$LOCALAPPDATA\Programs\Suvea"
RequestExecutionLevel user

; Version information
VIProductVersion "{{version}}.0"
VIAddVersionKey "ProductName" "Süvea"
VIAddVersionKey "FileVersion" "{{version}}"
VIAddVersionKey "ProductVersion" "{{version}}"
VIAddVersionKey "FileDescription" "Süvea"
VIAddVersionKey "CompanyName" "Süvea"

; MUI settings
!define MUI_ABORTWARNING
{{#if installer_icon}}
!define MUI_ICON "{{installer_icon}}"
!define MUI_UNICON "{{installer_icon}}"
{{/if}}
!define MUI_FINISHPAGE_RUN "$INSTDIR\{{main_binary_name}}"
!define MUI_FINISHPAGE_RUN_TEXT "$(MSG_LAUNCH_APP)"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(MSG_DESKTOP_ICON)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED

; Installer pages (no directory chooser — always $LOCALAPPDATA\Programs\Suvea)
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

; Uninstaller pages
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; Languages (NSIS automatically matches the Windows UI language)
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "Italian"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "Turkish"
!insertmacro MUI_LANGUAGE "Russian"

; Localized strings for all seven app languages
LangString MSG_CLOSE_APP ${LANG_ENGLISH} "Süvea is currently running. Please close it and click Retry to continue installing."
LangString MSG_CLOSE_APP ${LANG_GERMAN} "Süvea läuft gerade. Bitte schließe die App und klicke auf Wiederholen, um die Installation fortzusetzen."
LangString MSG_CLOSE_APP ${LANG_ITALIAN} "Süvea è attualmente in esecuzione. Chiudila e fai clic su Riprova per continuare l'installazione."
LangString MSG_CLOSE_APP ${LANG_SPANISH} "Süvea se está ejecutando actualmente. Ciérrala y haz clic en Reintentar para continuar la instalación."
LangString MSG_CLOSE_APP ${LANG_FRENCH} "Süvea est en cours d'exécution. Veuillez la fermer puis cliquer sur Réessayer pour continuer l'installation."
LangString MSG_CLOSE_APP ${LANG_TURKISH} "Süvea şu anda çalışıyor. Kuruluma devam etmek için lütfen kapatın ve Yeniden Dene'ye tıklayın."
LangString MSG_CLOSE_APP ${LANG_RUSSIAN} "Süvea сейчас запущена. Пожалуйста, закройте её и нажмите «Повторить», чтобы продолжить установку."

LangString MSG_CLOSE_APP_UN ${LANG_ENGLISH} "Süvea is currently running. Please close it and click Retry to continue uninstalling."
LangString MSG_CLOSE_APP_UN ${LANG_GERMAN} "Süvea läuft gerade. Bitte schließe die App und klicke auf Wiederholen, um die Deinstallation fortzusetzen."
LangString MSG_CLOSE_APP_UN ${LANG_ITALIAN} "Süvea è attualmente in esecuzione. Chiudila e fai clic su Riprova per continuare la disinstallazione."
LangString MSG_CLOSE_APP_UN ${LANG_SPANISH} "Süvea se está ejecutando actualmente. Ciérrala y haz clic en Reintentar para continuar la desinstalación."
LangString MSG_CLOSE_APP_UN ${LANG_FRENCH} "Süvea est en cours d'exécution. Veuillez la fermer puis cliquer sur Réessayer pour continuer la désinstallation."
LangString MSG_CLOSE_APP_UN ${LANG_TURKISH} "Süvea şu anda çalışıyor. Kaldırmaya devam etmek için lütfen kapatın ve Yeniden Dene'ye tıklayın."
LangString MSG_CLOSE_APP_UN ${LANG_RUSSIAN} "Süvea сейчас запущена. Пожалуйста, закройте её и нажмите «Повторить», чтобы продолжить удаление."

LangString MSG_LAUNCH_APP ${LANG_ENGLISH} "Start Süvea"
LangString MSG_LAUNCH_APP ${LANG_GERMAN} "Süvea starten"
LangString MSG_LAUNCH_APP ${LANG_ITALIAN} "Avvia Süvea"
LangString MSG_LAUNCH_APP ${LANG_SPANISH} "Iniciar Süvea"
LangString MSG_LAUNCH_APP ${LANG_FRENCH} "Lancer Süvea"
LangString MSG_LAUNCH_APP ${LANG_TURKISH} "Süvea'yı başlat"
LangString MSG_LAUNCH_APP ${LANG_RUSSIAN} "Запустить Süvea"

LangString MSG_DESKTOP_ICON ${LANG_ENGLISH} "Create desktop icon"
LangString MSG_DESKTOP_ICON ${LANG_GERMAN} "Desktop-Symbol erstellen"
LangString MSG_DESKTOP_ICON ${LANG_ITALIAN} "Crea icona sul desktop"
LangString MSG_DESKTOP_ICON ${LANG_SPANISH} "Crear icono en el escritorio"
LangString MSG_DESKTOP_ICON ${LANG_FRENCH} "Créer une icône sur le bureau"
LangString MSG_DESKTOP_ICON ${LANG_TURKISH} "Masaüstü simgesi oluştur"
LangString MSG_DESKTOP_ICON ${LANG_RUSSIAN} "Создать значок на рабочем столе"

LangString MSG_WEBVIEW2_FAILED ${LANG_ENGLISH} "Microsoft Edge WebView2 could not be installed automatically. Süvea needs WebView2 to run. Please install it from Microsoft and start Süvea again."
LangString MSG_WEBVIEW2_FAILED ${LANG_GERMAN} "Microsoft Edge WebView2 konnte nicht automatisch installiert werden. Süvea benötigt WebView2 zum Starten. Bitte installiere es von Microsoft und starte Süvea erneut."
LangString MSG_WEBVIEW2_FAILED ${LANG_ITALIAN} "Impossibile installare automaticamente Microsoft Edge WebView2. Süvea richiede WebView2 per funzionare. Installalo da Microsoft e avvia nuovamente Süvea."
LangString MSG_WEBVIEW2_FAILED ${LANG_SPANISH} "No se pudo instalar automáticamente Microsoft Edge WebView2. Süvea necesita WebView2 para ejecutarse. Instálalo desde Microsoft y vuelve a iniciar Süvea."
LangString MSG_WEBVIEW2_FAILED ${LANG_FRENCH} "Microsoft Edge WebView2 n'a pas pu être installé automatiquement. Süvea en a besoin pour fonctionner. Veuillez l'installer depuis Microsoft puis relancer Süvea."
LangString MSG_WEBVIEW2_FAILED ${LANG_TURKISH} "Microsoft Edge WebView2 otomatik olarak yüklenemedi. Süvea'nın çalışması için WebView2 gereklidir. Lütfen Microsoft'tan yükleyin ve Süvea'yı yeniden başlatın."
LangString MSG_WEBVIEW2_FAILED ${LANG_RUSSIAN} "Не удалось автоматически установить Microsoft Edge WebView2. Для работы Süvea требуется WebView2. Пожалуйста, установите его с сайта Microsoft и снова запустите Süvea."

; Verify that the installed suvea.exe is not currently running by attempting
; to open it for appending. Never kills processes.
!macro CHECK_APP_NOT_RUNNING LABEL_PREFIX MSG_ID
    ${Do}
        ${IfNot} ${FileExists} "$INSTDIR\{{main_binary_name}}"
            ${Break}
        ${EndIf}
        ClearErrors
        FileOpen $0 "$INSTDIR\{{main_binary_name}}" a
        ${IfNot} ${Errors}
            FileClose $0
            ${Break}
        ${EndIf}
        IfSilent 0 ${LABEL_PREFIX}_prompt
            SetErrorLevel 1
            Abort
        ${LABEL_PREFIX}_prompt:
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(${MSG_ID})" IDRETRY ${LABEL_PREFIX}_retry
            SetErrorLevel 1
            Abort
        ${LABEL_PREFIX}_retry:
    ${Loop}
!macroend

Function CreateDesktopShortcut
    CreateShortcut "$DESKTOP\Süvea.lnk" "$INSTDIR\{{main_binary_name}}" "" "$INSTDIR\{{main_binary_name}}" 0
FunctionEnd

Function EnsureNotRunning
    !insertmacro CHECK_APP_NOT_RUNNING inst MSG_CLOSE_APP
FunctionEnd

Function un.EnsureNotRunning
    !insertmacro CHECK_APP_NOT_RUNNING uninst MSG_CLOSE_APP_UN
FunctionEnd

Function .onInit
    ; Always install to the fixed per-user folder; ignore any /D= override.
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Suvea"
    Call EnsureNotRunning
FunctionEnd

Function un.onInit
    Call un.EnsureNotRunning
FunctionEnd

; Check Microsoft's documented Evergreen WebView2 Runtime registry keys.
; Sets $1 to "1" when installed, or "0" when missing.
Function CheckWebView2
    StrCpy $1 "0"
    ; Machine-wide (64-bit Windows WOW6432Node)
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 != ""
    ${AndIf} $0 != "0.0.0.0"
        StrCpy $1 "1"
        Return
    ${EndIf}
    ; Machine-wide (32-bit view / 32-bit Windows)
    ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 != ""
    ${AndIf} $0 != "0.0.0.0"
        StrCpy $1 "1"
        Return
    ${EndIf}
    ; Per-user installation
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 != ""
    ${AndIf} $0 != "0.0.0.0"
        StrCpy $1 "1"
        Return
    ${EndIf}
FunctionEnd

Section "Install"
    ; Re-check right before overwriting in case Süvea was launched during setup.
    Call EnsureNotRunning

    SetOutPath $INSTDIR

    ; Install main binary
    File "{{main_binary_path}}"

    {{#if installer_icon}}
    ; Install icon file for toast notifications (AppUserModelId IconUri).
    File "/oname=suvea.ico" "{{installer_icon}}"
    {{/if}}

    ; Install resources (update Uninstall section if resources are ever added)
    {{#each staged_files}}
    SetOutPath "$INSTDIR{{#if this.target_dir}}\{{this.target_dir}}{{/if}}"
    File "{{this.source}}"
    {{/each}}

    SetOutPath $INSTDIR

    ; Create uninstaller
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Start menu shortcuts (desktop icon is optional via the finish page checkbox)
    CreateDirectory "$SMPROGRAMS\Süvea"
    CreateShortcut "$SMPROGRAMS\Süvea\Süvea.lnk" "$INSTDIR\{{main_binary_name}}" "" "$INSTDIR\{{main_binary_name}}" 0
    CreateShortcut "$SMPROGRAMS\Süvea\Uninstall Süvea.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0

    ; Register AppUserModelId so Windows reminders show "Süvea" and our icon
    WriteRegStr HKCU "Software\Classes\AppUserModelId\{{bundle_id}}" \
        "DisplayName" "Süvea"
    {{#if installer_icon}}
    WriteRegStr HKCU "Software\Classes\AppUserModelId\{{bundle_id}}" \
        "IconUri" "$INSTDIR\suvea.ico"
    {{/if}}

    ; Write registry keys for Windows Installed apps
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "DisplayName" "Süvea"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "DisplayVersion" "{{version}}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "Publisher" "Süvea"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "DisplayIcon" "$INSTDIR\{{main_binary_name}}"
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "NoRepair" 1

    ; Get installed size
    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    IntFmt $0 "0x%08X" $0
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}" \
        "EstimatedSize" "$0"

    {{#if install_webview}}
    ; Install WebView2 bootstrapper only when no runtime is already present.
    Call CheckWebView2
    ${If} $1 == "0"
        StrCpy $0 0
        {{webview_install_code}}
        SetOutPath $INSTDIR
        ${If} $0 != 0
            MessageBox MB_OK|MB_ICONEXCLAMATION "$(MSG_WEBVIEW2_FAILED)" /SD IDOK
        ${EndIf}
    ${EndIf}
    {{/if}}
SectionEnd

Section "Uninstall"
    Call un.EnsureNotRunning

    ; Delete only the files installed by this installer — never RMDir /r.
    Delete "$INSTDIR\{{main_binary_name}}"
    {{#if installer_icon}}
    Delete "$INSTDIR\suvea.ico"
    {{/if}}
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"

    ; Remove only the shortcuts we created — never RMDir /r.
    Delete "$SMPROGRAMS\Süvea\Süvea.lnk"
    Delete "$SMPROGRAMS\Süvea\Uninstall Süvea.lnk"
    RMDir "$SMPROGRAMS\Süvea"
    ; Remove desktop icon if the user opted in (leaves everything else untouched).
    Delete "$DESKTOP\Süvea.lnk"

    ; Remove registry keys (entries in %LOCALAPPDATA%\dev.suvea.app\svea_data are kept).
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\{{bundle_id}}"
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\{{bundle_id}}"
SectionEnd
