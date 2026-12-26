; Voxelle NSIS installer hooks (Tauri v2).
; Automatically closes a running instance and silently removes a previous NSIS
; installation before laying down the new files. User data, history, settings,
; and models are preserved (no /DELETE flag is passed to the old uninstaller).

!macro NSIS_HOOK_PREINSTALL
  Push $R0
  DetailPrint "Stopping Voxelle if running..."
  nsExec::Exec 'taskkill /IM "voxelle.exe" /F'
  Pop $R0

  ReadRegStr $R0 SHCTX "${MANUPRODUCTKEY}" ""
  ${If} $R0 != ""
    ${If} ${FileExists} "$R0\uninstall.exe"
      DetailPrint "Removing previous Voxelle installation..."
      ExecWait '"$R0\uninstall.exe" /S _?=$R0'
      ${If} $R0 != $INSTDIR
        Delete "$R0\uninstall.exe"
        RMDir "$R0"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $R0
!macroend
