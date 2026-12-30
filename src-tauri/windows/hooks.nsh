; Shown in Settings > Apps and on Start menu / desktop shortcuts.
; productName stays "di-irc": that is the install folder (%LOCALAPPDATA%\di-irc),
; the uninstall registry key, and the name the next installer uses to find this app.
; Message history lives in the WebView data directory, which follows identifier
; (com.diirc.app), not this display name.
!define LUNA_DISPLAY_NAME "Luna IRC"

; Rename a shortcut only when it points at this install, so an unrelated .lnk is left alone.
!macro RenameOwnedShortcut _from _to _target
  !insertmacro IsShortcutTarget "${_from}" "${_target}"
  Pop $0
  ${If} $0 = 1
    Delete "${_to}"
    ClearErrors
    Rename "${_from}" "${_to}"
  ${EndIf}
!macroend

!macro ApplyLunaDisplayName
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${LUNA_DISPLAY_NAME}"
  !insertmacro RenameOwnedShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$SMPROGRAMS\${LUNA_DISPLAY_NAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro RenameOwnedShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$DESKTOP\${LUNA_DISPLAY_NAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
!macroend

!macro DeleteLunaShortcut _path
  ${If} ${FileExists} "${_path}"
    !insertmacro UnpinShortcut "${_path}"
    Delete "${_path}"
  ${EndIf}
!macroend

; This file is included before PRODUCTNAME and MAINBINARYNAME are defined. Macros are fine, they are expanded
; later, but the function below is compiled at once, so it gets its paths from these variables.
Var LunaProgram
Var LunaDesktopShortcut

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro ApplyLunaDisplayName
  StrCpy $LunaProgram "$INSTDIR\${MAINBINARYNAME}.exe"
  StrCpy $LunaDesktopShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
!macroend

; The finish page creates the desktop shortcut after POSTINSTALL.
; The variables are empty when nothing was installed, as in a cancelled setup.
Function .onGUIEnd
  ${If} $LunaProgram != ""
    !insertmacro RenameOwnedShortcut "$LunaDesktopShortcut" "$DESKTOP\${LUNA_DISPLAY_NAME}.lnk" "$LunaProgram"
  ${EndIf}
FunctionEnd

; Skip during an update: the updater does not recreate shortcuts, so deleting them here
; would remove the Start menu entry.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro DeleteLunaShortcut "$SMPROGRAMS\${LUNA_DISPLAY_NAME}.lnk"
    !insertmacro DeleteLunaShortcut "$DESKTOP\${LUNA_DISPLAY_NAME}.lnk"
    ; The unpacked native client (src/handover.rs). Only the program is here; its settings are in $APPDATA.
    RMDir /r "$LOCALAPPDATA\luna-native"
  ${EndIf}
!macroend
