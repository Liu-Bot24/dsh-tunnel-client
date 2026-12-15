; UUIDv5(app.dshtunnel.client) using electron-builder's NSIS namespace.
!define LEGACY_ID "d27785ec-883d-5ee4-ba98-4d8ef5a92ef1"
!define LEGACY_UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${LEGACY_ID}"

!macro NSIS_HOOK_PREINSTALL
  Push $0
  Push $1
  Push $2
  ReadRegStr $0 HKCU "${LEGACY_UNINSTALL}" "UninstallString"
  StrCmp $0 "" legacy_done
  ReadRegStr $1 HKCU "Software\${LEGACY_ID}" "InstallLocation"
  StrCmp $1 "" legacy_error
  ; Match the original per-user entry exactly. Never evaluate a registry command.
  StrCmp $0 '"$1\Uninstall DSH Tunnel.exe" /currentuser' 0 legacy_error
  IfFileExists "$1\Uninstall DSH Tunnel.exe" 0 legacy_error
  IfFileExists "$1\DSH Tunnel.exe" 0 legacy_error
  InitPluginsDir
  ClearErrors
  CopyFiles /SILENT "$1\Uninstall DSH Tunnel.exe" "$PLUGINSDIR\dsh-legacy-uninstall.exe"
  IfErrors legacy_error
  ExecWait '"$PLUGINSDIR\dsh-legacy-uninstall.exe" /S /KEEP_APP_DATA /currentuser --updated _?=$1' $2
  IfErrors legacy_error
  StrCmp $2 "0" 0 legacy_error
  ReadRegStr $0 HKCU "${LEGACY_UNINSTALL}" "UninstallString"
  StrCmp $0 "" legacy_done
legacy_error:
  MessageBox MB_OK|MB_ICONSTOP "Please quit and uninstall the previous DSH Tunnel before continuing. Keep your application data." /SD IDOK
  Abort
legacy_done:
  ClearErrors
  Pop $2
  Pop $1
  Pop $0
!macroend
