; W4-04 synchronous package lifecycle owner.
; Included only by installer-lifecycle-wrapper.nsh in the package-only custom
; Tauri 2.11.2 NSIS template. Correctness is owned synchronously here; the
; legacy .onInstFailed / un.onUninstFailed callbacks are compatibility
; dispatch shims only.

; Stage 0 is inactive, stage 5 is successful completion, and stages 2-4 are
; monotonic after generated product mutation begins. Failure owners never
; rewrite a later stage to an earlier one.
!define ZC_LIFECYCLE_STAGE_INACTIVE 0
!define ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION 1
!define ZC_LIFECYCLE_STAGE_FILE_MUTATION 2
!define ZC_LIFECYCLE_STAGE_GENERATED_MUTATION 3
!define ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION 4
!define ZC_LIFECYCLE_STAGE_COMPLETE 5

; ---------------------------------------------------------------------------
; Desktop app gate. The exact-owned Global Index service must already be
; STOPPED before these name-only process operations are permitted.
; ---------------------------------------------------------------------------

Function ZCResolveMainAppGate
  StrCpy $ZC_LIFECYCLE_GATE_OK 0
  nsis_tauri_utils::StrReplace "$(appRunningOkKill)" "{{product_name}}" "${PRODUCTNAME}"
  Pop $R2
  nsis_tauri_utils::StrReplace "$(failedToKillApp)" "{{product_name}}" "${PRODUCTNAME}"
  Pop $R3

  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  ${If} $R0 != 0
    StrCpy $ZC_LIFECYCLE_GATE_OK 1
    Return
  ${EndIf}

  IfSilent zc_install_gate_kill zc_install_gate_prompt
zc_install_gate_prompt:
  MessageBox MB_OKCANCEL "$R2" IDOK zc_install_gate_kill IDCANCEL zc_install_gate_cancel
zc_install_gate_kill:
  nsis_tauri_utils::KillProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  Sleep 500
  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  ${If} $R0 != 0
    StrCpy $ZC_LIFECYCLE_GATE_OK 1
    Return
  ${EndIf}
  MessageBox MB_ICONSTOP|MB_OK "$R3" /SD IDOK
zc_install_gate_cancel:
FunctionEnd

Function un.ZCResolveMainAppGate
  StrCpy $ZC_LIFECYCLE_GATE_OK 0
  nsis_tauri_utils::StrReplace "$(appRunningOkKill)" "{{product_name}}" "${PRODUCTNAME}"
  Pop $R2
  nsis_tauri_utils::StrReplace "$(failedToKillApp)" "{{product_name}}" "${PRODUCTNAME}"
  Pop $R3

  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  ${If} $R0 != 0
    StrCpy $ZC_LIFECYCLE_GATE_OK 1
    Return
  ${EndIf}

  IfSilent zc_uninstall_gate_kill zc_uninstall_gate_prompt
zc_uninstall_gate_prompt:
  MessageBox MB_OKCANCEL "$R2" IDOK zc_uninstall_gate_kill IDCANCEL zc_uninstall_gate_cancel
zc_uninstall_gate_kill:
  nsis_tauri_utils::KillProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  Sleep 500
  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $R0
  ${If} $R0 != 0
    StrCpy $ZC_LIFECYCLE_GATE_OK 1
    Return
  ${EndIf}
  MessageBox MB_ICONSTOP|MB_OK "$R3" /SD IDOK
zc_uninstall_gate_cancel:
FunctionEnd

; ---------------------------------------------------------------------------
; Exact-owned service stop. Runtime state is consulted only after ImagePath
; ownership has been re-read. These functions never Abort so the caller owns
; synchronous recovery.
; ---------------------------------------------------------------------------

Function ZCStopCapturedServiceForLifecycle
  StrCpy $ZC_LIFECYCLE_STOP_OK 0
  Call ReadZenCanvasIndexServiceOwnership
  ${If} $ZC_PREEXISTING_SERVICE == 0
    ${If} $ZC_INDEX_SERVICE_OWNERSHIP == 0
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
    Return
  ${EndIf}

  Call ReadZenCanvasIndexServiceRuntimeState
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 2
    StrCpy $ZC_LIFECYCLE_STOP_OK 1
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 3
    Call WaitForZenCanvasIndexServiceStopped
    ${If} $ZC_INDEX_SERVICE_STOPPED_READY == 1
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE != 1
    Return
  ${EndIf}

  Call ReadZenCanvasIndexServiceOwnership
  ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
    Return
  ${EndIf}
  nsExec::ExecToStack '"$SYSDIR\sc.exe" stop "${ZC_INDEX_SERVICE_NAME}"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    Call ReadZenCanvasIndexServiceOwnership
    ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
      Return
    ${EndIf}
    Call ReadZenCanvasIndexServiceRuntimeState
    ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 2
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  Call WaitForZenCanvasIndexServiceStopped
  ${If} $ZC_INDEX_SERVICE_STOPPED_READY == 1
    StrCpy $ZC_LIFECYCLE_STOP_OK 1
  ${EndIf}
FunctionEnd

Function un.ZCStopCapturedServiceForLifecycle
  StrCpy $ZC_LIFECYCLE_STOP_OK 0
  Call un.ReadZenCanvasIndexServiceOwnership
  ${If} $ZC_UNINSTALL_ORIGINAL_SERVICE == 0
    ${If} $ZC_INDEX_SERVICE_OWNERSHIP == 0
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
    Return
  ${EndIf}

  Call un.ReadZenCanvasIndexServiceRuntimeState
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 2
    StrCpy $ZC_LIFECYCLE_STOP_OK 1
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 3
    Call un.WaitForZenCanvasIndexServiceStopped
    ${If} $ZC_INDEX_SERVICE_STOPPED_READY == 1
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE != 1
    Return
  ${EndIf}

  Call un.ReadZenCanvasIndexServiceOwnership
  ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
    Return
  ${EndIf}
  nsExec::ExecToStack '"$SYSDIR\sc.exe" stop "${ZC_INDEX_SERVICE_NAME}"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    Call un.ReadZenCanvasIndexServiceOwnership
    ${If} $ZC_INDEX_SERVICE_OWNERSHIP != 1
      Return
    ${EndIf}
    Call un.ReadZenCanvasIndexServiceRuntimeState
    ${If} $ZC_INDEX_SERVICE_RUNTIME_STATE == 2
      StrCpy $ZC_LIFECYCLE_STOP_OK 1
    ${EndIf}
    Return
  ${EndIf}
  Call un.WaitForZenCanvasIndexServiceStopped
  ${If} $ZC_INDEX_SERVICE_STOPPED_READY == 1
    StrCpy $ZC_LIFECYCLE_STOP_OK 1
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------
; Non-aborting Preview withdrawal. Core values are strict because the complete
; core was validated before any service mutation. Association slots remain
; conflict-safe: only the exact Zen production CLSID is withdrawn.
; ---------------------------------------------------------------------------

!macro ZC_LIFECYCLE_WITHDRAW_ASSOC PATH ROLLBACK_FUNCTION NOTIFY_FUNCTION
  !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${PATH}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}" ${ZC_REG_STRING_SZ_ONLY}
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
    !insertmacro ZC_RECORD_REG_VALUE "${PATH}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}"
    ${If} $ZC_PREVIEW_TXN_CAPTURE_OK != 1
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${EndIf}
    ClearErrors
    DeleteRegValue HKLM "${PATH}" ""
    !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${PATH}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}" ${ZC_REG_STRING_SZ_ONLY}
    ${If} ${Errors}
    ${OrIf} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${EndIf}
  ${ElseIf} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_UNKNOWN}
    Call ${ROLLBACK_FUNCTION}
    Call ${NOTIFY_FUNCTION}
    StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
    Return
  ${EndIf}
!macroend

!macro ZC_LIFECYCLE_WITHDRAW_CORE PATH NAME EXPECTED ROLLBACK_FUNCTION NOTIFY_FUNCTION
  ${If} $ZC_PREVIEW_CORE_PRESENT == 1
    !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${PATH}" "${NAME}" "${EXPECTED}" ${ZC_REG_STRING_SZ_ONLY}
    ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_EXACT}
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${EndIf}
    !insertmacro ZC_RECORD_REG_VALUE "${PATH}" "${NAME}" "${EXPECTED}"
    ${If} $ZC_PREVIEW_TXN_CAPTURE_OK != 1
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${EndIf}
    ClearErrors
    DeleteRegValue HKLM "${PATH}" "${NAME}"
    !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${PATH}" "${NAME}" "${EXPECTED}" ${ZC_REG_STRING_SZ_ONLY}
    ${If} ${Errors}
    ${OrIf} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${EndIf}
  ${EndIf}
!macroend

!macro ZC_LIFECYCLE_REMOVE_STALE_BODY ROLLBACK_FUNCTION NOTIFY_FUNCTION
  SetRegView 64
  StrCpy $0 0
zc_lifecycle_stale_loop:
  !insertmacro ZC_REG_ENUM_KEY_STATE ${ZC_REG_ROOT_HKLM} "${ZC_PREVIEW_ASSOCIATION_ROOT}" $0
  ${If} $ZC_REG_ENUM_STATE == ${ZC_REG_ENUM_END}
    Return
  ${ElseIf} $ZC_REG_ENUM_STATE == ${ZC_REG_ENUM_UNKNOWN}
    Call ${ROLLBACK_FUNCTION}
    Call ${NOTIFY_FUNCTION}
    StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
    Return
  ${EndIf}
  StrCpy $1 $ZC_REG_ENUM_NAME
  StrCpy $2 $1 1
  ${If} $2 == "."
    !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${ZC_PREVIEW_ASSOCIATION_ROOT}\$1\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}" ${ZC_REG_STRING_SZ_ONLY}
    ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_UNKNOWN}
      Call ${ROLLBACK_FUNCTION}
      Call ${NOTIFY_FUNCTION}
      StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
      Return
    ${ElseIf} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
      !insertmacro ZC_RECORD_REG_VALUE "${ZC_PREVIEW_ASSOCIATION_ROOT}\$1\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}"
      ${If} $ZC_PREVIEW_TXN_CAPTURE_OK != 1
        Call ${ROLLBACK_FUNCTION}
        Call ${NOTIFY_FUNCTION}
        StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
        Return
      ${EndIf}
      ClearErrors
      DeleteRegValue HKLM "${ZC_PREVIEW_ASSOCIATION_ROOT}\$1\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ""
      !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKLM} "${ZC_PREVIEW_ASSOCIATION_ROOT}\$1\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" "" "${ZC_PREVIEW_PRODUCTION_CLSID}" ${ZC_REG_STRING_SZ_ONLY}
      ${If} ${Errors}
      ${OrIf} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
        Call ${ROLLBACK_FUNCTION}
        Call ${NOTIFY_FUNCTION}
        StrCpy $ZC_LIFECYCLE_PREVIEW_OK 0
        Return
      ${EndIf}
      Goto zc_lifecycle_stale_loop
    ${EndIf}
  ${EndIf}
  IntOp $0 $0 + 1
  Goto zc_lifecycle_stale_loop
!macroend

Function ZCLifecycleRemoveStalePreviewAssociations
  !insertmacro ZC_LIFECYCLE_REMOVE_STALE_BODY RollbackZenCanvasPreviewRegistration NotifyZenCanvasPreviewAssociationChanged
FunctionEnd

Function un.ZCLifecycleRemoveStalePreviewAssociations
  !insertmacro ZC_LIFECYCLE_REMOVE_STALE_BODY un.RollbackZenCanvasPreviewRegistration un.NotifyZenCanvasPreviewAssociationChanged
FunctionEnd

!macro ZC_LIFECYCLE_WITHDRAW_PREVIEW_BODY ROLLBACK_FUNCTION STALE_FUNCTION NOTIFY_FUNCTION
  SetRegView 64
  StrCpy $ZC_LIFECYCLE_PREVIEW_OK 1
  StrCpy $ZC_PREVIEW_TXN_COUNT 0
  StrCpy $ZC_PREVIEW_ROLLBACK_CLEAN 1
  StrCpy $ZC_PREVIEW_QUIESCE_ACTIVE 1

  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_01}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_02}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_03}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_04}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_05}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_06}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_07}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_08}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_09}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_10}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_11}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_12}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_13}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_14}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_15}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_ASSOC "${ZC_PREVIEW_ASSOCIATION_ROOT}\${ZC_PREVIEW_EXTENSION_16}\shellex\${ZC_PREVIEW_SHELLEX_CATEGORY}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}

  !insertmacro ZC_LIFECYCLE_WITHDRAW_CORE "${ZC_PREVIEW_HANDLERS_KEY}" "${ZC_PREVIEW_PRODUCTION_CLSID}" "${ZC_PREVIEW_FRIENDLY_NAME}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_CORE "${ZC_PREVIEW_INPROC_KEY}" "" "$ZC_PREVIEW_DLL_PROBE_PATH" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_CORE "${ZC_PREVIEW_INPROC_KEY}" "ThreadingModel" "${ZC_PREVIEW_THREADING_MODEL}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_CORE "${ZC_PREVIEW_CLSID_KEY}" "AppID" "${ZC_PREVIEW_PREVHOST_APP_ID}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}
  !insertmacro ZC_LIFECYCLE_WITHDRAW_CORE "${ZC_PREVIEW_CLSID_KEY}" "" "${ZC_PREVIEW_FRIENDLY_NAME}" ${ROLLBACK_FUNCTION} ${NOTIFY_FUNCTION}

  Call ${STALE_FUNCTION}
  ${If} $ZC_LIFECYCLE_PREVIEW_OK != 1
    Return
  ${EndIf}
  ; Registration withdrawal plus the shell notification is the lifecycle
  ; quiesce boundary. Exact DLL servicing is owned by the generated resource
  ; macro; release polling is not a hard pre-file gate.
  Call ${NOTIFY_FUNCTION}
  StrCpy $ZC_LIFECYCLE_PREVIEW_OK 1
!macroend

Function ZCQuiescePreviewForLifecycle
  !insertmacro ZC_LIFECYCLE_WITHDRAW_PREVIEW_BODY RollbackZenCanvasPreviewRegistration ZCLifecycleRemoveStalePreviewAssociations NotifyZenCanvasPreviewAssociationChanged
FunctionEnd

Function un.ZCQuiescePreviewForLifecycle
  !insertmacro ZC_LIFECYCLE_WITHDRAW_PREVIEW_BODY un.RollbackZenCanvasPreviewRegistration un.ZCLifecycleRemoveStalePreviewAssociations un.NotifyZenCanvasPreviewAssociationChanged
FunctionEnd

; ---------------------------------------------------------------------------
; Reversible recovery and MUI cancellation ownership.
; ---------------------------------------------------------------------------

Function ZCRecoverInstallReversible
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE != ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
    Return
  ${EndIf}
  ${If} $ZC_LIFECYCLE_INSTALL_RECOVERY_DONE == 1
    Return
  ${EndIf}
  StrCpy $ZC_LIFECYCLE_INSTALL_RECOVERY_DONE 1
  ${If} $ZC_PREVIEW_QUIESCE_ACTIVE == 1
    Call RollbackZenCanvasPreviewQuiesce
  ${EndIf}
  ${If} $ZC_PREVIEW_ROLLBACK_CLEAN != 1
    StrCpy $ZC_LIFECYCLE_PREVIEW_FAILURE_CLEAN 0
  ${EndIf}
  StrCpy $ZC_POSTINSTALL_SERVICE_CLEAN 1
  Call RestoreZenCanvasPreexistingService
  StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_INACTIVE}
  StrCpy $ZC_INSTALL_LIFECYCLE_ACTIVE 0
FunctionEnd

Function un.ZCRecoverUninstallReversible
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE != ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
    Return
  ${EndIf}
  ${If} $ZC_LIFECYCLE_UNINSTALL_RECOVERY_DONE == 1
    Return
  ${EndIf}
  StrCpy $ZC_LIFECYCLE_UNINSTALL_RECOVERY_DONE 1
  ${If} $ZC_PREVIEW_QUIESCE_ACTIVE == 1
    Call un.RollbackZenCanvasPreviewQuiesce
    ${If} $ZC_PREVIEW_ROLLBACK_CLEAN == 1
      Call un.VerifyZenCanvasPreviewRecovery
    ${Else}
      StrCpy $ZC_UNINSTALL_PREVIEW_RECOVERED 0
    ${EndIf}
  ${Else}
    StrCpy $ZC_UNINSTALL_PREVIEW_RECOVERED 1
  ${EndIf}
  Call un.RestoreZenCanvasOriginalService
  StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_INACTIVE}
  StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_INACTIVE}
FunctionEnd

Function ZCLifecycleUserAbort
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE == ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
    Call ZCRecoverInstallReversible
    ${If} $ZC_POSTINSTALL_SERVICE_CLEAN != 1
      Abort
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE >= ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
    Abort
  ${EndIf}
FunctionEnd

Function un.ZCLifecycleUserAbort
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE == ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
    Call un.ZCRecoverUninstallReversible
    ${If} $ZC_UNINSTALL_PREVIEW_RECOVERED != 1
    ${OrIf} $ZC_UNINSTALL_SERVICE_CLEAN != 1
      Abort
    ${EndIf}
    Return
  ${EndIf}
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE >= ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
    Abort
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------
; Install / repair lifecycle.
; ---------------------------------------------------------------------------

Function ZCInitializeInstallLifecycle
  StrCpy $ZC_MAIN_BINARY_FILENAME "${MAINBINARYNAME}.exe"
  StrCpy $ZC_UNINSTALLER_REGISTRY_KEY "${UNINSTKEY}"
  StrCpy $ZC_MANUFACTURER_PRODUCT_KEY "${MANUPRODUCTKEY}"
  StrCpy $ZC_PRODUCT_NAME "${PRODUCTNAME}"
  StrCpy $ZC_MANUFACTURER_NAME "${MANUFACTURER}"
  StrCpy $ZC_INDEX_SERVICE_CREATED 0
  StrCpy $ZC_INDEX_SERVICE_CREATE_SUCCEEDED 0
  StrCpy $ZC_INDEX_SERVICE_CREATE_OWNERSHIP_VERIFIED 0
  StrCpy $ZC_POSTINSTALL_ACTIVE 0
  StrCpy $ZC_POSTINSTALL_SERVICE_CLEAN 1
  StrCpy $ZC_POSTINSTALL_METADATA_CLEAN 1
  StrCpy $ZC_INSTALL_FAILURE_OWNER_DONE 0
  StrCpy $ZC_LIFECYCLE_PRODUCT_COHERENT 0
  StrCpy $ZC_LIFECYCLE_PREVIEW_FAILURE_CLEAN 1
  StrCpy $ZC_INSTALL_LIFECYCLE_ACTIVE 1
  StrCpy $ZC_PREVIEW_QUIESCE_ACTIVE 0
  StrCpy $ZC_PREVIEW_TXN_COUNT 0
  StrCpy $ZC_PREVIEW_ROLLBACK_CLEAN 1
  StrCpy $ZC_PREEXISTING_SERVICE 0
  StrCpy $ZC_PREEXISTING_SERVICE_WAS_RUNNING 0
  StrCpy $ZC_PREEXISTING_SERVICE_STATE_CAPTURED 0
  StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
  StrCpy $ZC_LIFECYCLE_INSTALL_RECOVERY_DONE 0
  Call ZCResetPreviewDllMutationState

  ; All ownership/evidence is validated before the first service state change.
  Call ValidateLegacyZenCanvasIndexServiceAbsent
  Call ValidateZenCanvasPreexistingProduct
  Call ValidateZenCanvasPreviewCore
  Call ValidateZenCanvasIndexServiceOwnership
  ${If} $ZC_PREEXISTING_PRODUCT == 0
  ${AndIf} $ZC_INDEX_SERVICE_OWNERSHIP == 1
    MessageBox MB_ICONSTOP|MB_OK "A Fylura Global Index service already exists without consistent Tauri product metadata. Installation was not changed." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  ${If} $ZC_INDEX_SERVICE_OWNERSHIP == 1
    StrCpy $ZC_PREEXISTING_SERVICE 1
    Call CaptureZenCanvasPreexistingServiceState
  ${EndIf}
FunctionEnd

Function ZCPrepareInstallLifecycle
  Call ZCInitializeInstallLifecycle

  ; 1) SCM-owned service stop. 2) name-only desktop app gate. 3) Preview
  ; withdrawal + Shell notification. Exact DLL servicing is performed around
  ; the generated resource mutation.
  Call ZCStopCapturedServiceForLifecycle
  ${If} $ZC_LIFECYCLE_STOP_OK != 1
    Call ZCRecoverInstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura could not stop the exact captured Global Index service before file mutation. The captured service state was restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  Call ZCResolveMainAppGate
  ${If} $ZC_LIFECYCLE_GATE_OK != 1
    Call ZCRecoverInstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura installation was cancelled or the desktop process could not be closed before file mutation. The captured service state was restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  Call ZCQuiescePreviewForLifecycle
  ${If} $ZC_LIFECYCLE_PREVIEW_OK != 1
    Call ZCRecoverInstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura could not withdraw the exact Preview Handler registration before file mutation. Preview and the captured service state were restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd

Function ZCMarkInstallIrreversible
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
    StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
  ${EndIf}
FunctionEnd

Function ZCMarkInstallGeneratedMutation
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
    StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
  ${EndIf}
FunctionEnd

Function ZCMarkInstallPostGeneratedIntegration
  ${If} $ZC_LIFECYCLE_INSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
    StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
  ${EndIf}
FunctionEnd

Function ZCFailInstallReversible
  Call ZCRecoverInstallReversible
  MessageBox MB_ICONSTOP|MB_OK "Fylura could not replace the main executable before generated install mutation became irreversible. The prior Preview and captured service state were restored where verifiable." /SD IDOK
  SetErrorLevel 2
  Abort
FunctionEnd

Function ZCFailInstallPartial
  ${If} $ZC_POSTINSTALL_FAILURE_REASON == ""
    StrCpy $ZC_POSTINSTALL_FAILURE_REASON "The generated NSIS install section failed before the product lifecycle completed."
  ${EndIf}
  SetErrorLevel 2
  Call ZCHandleGeneratedInstallFailureFinal
  MessageBox MB_ICONSTOP|MB_OK "Fylura installation did not complete after generated product mutation began. Preview remains withdrawn unless exact current product coherence proved a safe rollback; service and fresh metadata cleanup were limited to exact ownership evidence." /SD IDOK
  Abort
FunctionEnd

Function ZCFinishInstallLifecycle
  StrCpy $ZC_LIFECYCLE_INSTALL_STAGE ${ZC_LIFECYCLE_STAGE_COMPLETE}
  StrCpy $ZC_LIFECYCLE_INSTALL_RECOVERY_DONE 1
  StrCpy $ZC_INSTALL_LIFECYCLE_ACTIVE 0
FunctionEnd

; ---------------------------------------------------------------------------
; Uninstall lifecycle.
; ---------------------------------------------------------------------------

Function un.ZCInitializeUninstallLifecycle
  StrCpy $ZC_MAIN_BINARY_FILENAME "${MAINBINARYNAME}.exe"
  StrCpy $ZC_UNINSTALLER_REGISTRY_KEY "${UNINSTKEY}"
  StrCpy $ZC_MANUFACTURER_PRODUCT_KEY "${MANUPRODUCTKEY}"
  StrCpy $ZC_PRODUCT_NAME "${PRODUCTNAME}"
  StrCpy $ZC_MANUFACTURER_NAME "${MANUFACTURER}"
  StrCpy $ZC_EXPECTED_INSTALL_LOCATION "$\"$INSTDIR$\""
  StrCpy $ZC_EXPECTED_UNINSTALL_STRING "$\"$INSTDIR\uninstall.exe$\""
  StrCpy $ZC_EXPECTED_DISPLAY_ICON "$\"$INSTDIR\$ZC_MAIN_BINARY_FILENAME$\""
  StrCpy $ZC_EXPECTED_DISPLAY_VERSION "${VERSION}"
  StrCpy $ZC_EXPECTED_PUBLISHER "$ZC_MANUFACTURER_NAME"
  StrCpy $ZC_EXPECTED_HOMEPAGE "${HOMEPAGE}"
  ${GetSize} "$INSTDIR" "/M=uninstall.exe /S=0K /G=0" $0 $1 $2
  IntOp $0 $0 + ${ESTIMATEDSIZE}
  StrCpy $ZC_EXPECTED_ESTIMATED_SIZE $0
  StrCpy $ZC_PREVIEW_ARTIFACT_REMOVED 0
  ; The generated uninstall section must prove service cleanup after the main
  ; binary reaches the irreversible boundary before any remaining files go.
  StrCpy $ZC_UNINSTALL_SERVICE_CLEAN 0
  StrCpy $ZC_UNINSTALL_REGISTRATION_CLEAN 0
  StrCpy $ZC_UNINSTALL_MANUFACTURER_CLEAN 0
  StrCpy $ZC_UNINSTALL_STARTUP_CLEAN 0
  StrCpy $ZC_PREVIEW_QUIESCE_ACTIVE 0
  StrCpy $ZC_PREVIEW_TXN_COUNT 0
  StrCpy $ZC_PREVIEW_ROLLBACK_CLEAN 1
  Call un.ZCResetPreviewDllMutationState
  StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_INACTIVE}
  StrCpy $ZC_UNINSTALL_RECOVERY_DONE 0
  StrCpy $ZC_UNINSTALL_ORIGINAL_SERVICE 0
  StrCpy $ZC_UNINSTALL_ORIGINAL_SERVICE_WAS_RUNNING 0
  StrCpy $ZC_UNINSTALL_SERVICE_STATE_CAPTURED 0
  StrCpy $ZC_UNINSTALL_PREDELETE_EVIDENCE_CAPTURED 0
  StrCpy $ZC_UNINSTALL_PREDELETE_COHERENT 0
  StrCpy $ZC_UNINSTALL_PREVIEW_RECOVERED 0
  StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
  StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_REVERSIBLE_PREPARATION}
  StrCpy $ZC_LIFECYCLE_UNINSTALL_RECOVERY_DONE 0

  ; Capture every authority before the service is stopped.
  Call un.ValidateZenCanvasPreviewCore
  Call un.ValidateZenCanvasIndexServiceOwnership
  Call un.CaptureZenCanvasOriginalServiceState
  Call un.CheckZenCanvasPreDeleteProductEvidence
  ${If} $ZC_UNINSTALL_PREDELETE_COHERENT != 1
    MessageBox MB_ICONSTOP|MB_OK "The installed Fylura product could not be verified as a coherent pre-delete installation. Uninstall was not changed." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  StrCpy $ZC_UNINSTALL_PREDELETE_EVIDENCE_CAPTURED 1
FunctionEnd

Function un.ZCPrepareUninstallLifecycle
  Call un.ZCInitializeUninstallLifecycle

  ; 1) SCM-owned service stop. 2) name-only desktop app gate. 3) Preview
  ; withdrawal + Shell notification. Exact DLL servicing is performed around
  ; the generated resource deletion.
  Call un.ZCStopCapturedServiceForLifecycle
  ${If} $ZC_LIFECYCLE_STOP_OK != 1
    Call un.ZCRecoverUninstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura could not stop the exact captured Global Index service before uninstall deletion. The original service state was restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  Call un.ZCResolveMainAppGate
  ${If} $ZC_LIFECYCLE_GATE_OK != 1
    Call un.ZCRecoverUninstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura uninstall was cancelled or the desktop process could not be closed before file deletion. The original service state was restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  Call un.ZCQuiescePreviewForLifecycle
  ${If} $ZC_LIFECYCLE_PREVIEW_OK != 1
    Call un.ZCRecoverUninstallReversible
    MessageBox MB_ICONSTOP|MB_OK "Fylura could not withdraw the exact Preview Handler registration before file deletion. Preview and the original service state were restored where verifiable." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd

Function un.ZCMarkUninstallIrreversible
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
    StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
  ${EndIf}
  ${If} $ZC_UNINSTALL_LIFECYCLE_STAGE < ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
    StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_FILE_MUTATION}
  ${EndIf}
FunctionEnd

Function un.ZCMarkUninstallGeneratedMutation
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
    StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
  ${EndIf}
  ${If} $ZC_UNINSTALL_LIFECYCLE_STAGE < ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
    StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
  ${EndIf}
FunctionEnd

Function un.ZCMarkUninstallPostGeneratedIntegration
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
    StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
  ${EndIf}
  ${If} $ZC_UNINSTALL_LIFECYCLE_STAGE < ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
    StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_POST_GENERATED_INTEGRATION}
  ${EndIf}
FunctionEnd

Function un.ZCFailUninstallReversible
  Call un.ZCRecoverUninstallReversible
  MessageBox MB_ICONSTOP|MB_OK "Fylura could not delete the main executable before uninstall became irreversible. Preview and the original service state were restored where verifiable." /SD IDOK
  SetErrorLevel 2
  Abort
FunctionEnd

Function un.ZCFailUninstallPartial
  ${If} $ZC_LIFECYCLE_UNINSTALL_STAGE < ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
    StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
  ${EndIf}
  ${If} $ZC_UNINSTALL_LIFECYCLE_STAGE < ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
    StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_GENERATED_MUTATION}
  ${EndIf}
  SetErrorLevel 2
  ${If} $ZC_PREVIEW_QUIESCE_ACTIVE == 1
    Call un.CommitZenCanvasPreviewQuiesce
  ${EndIf}
  MessageBox MB_ICONSTOP|MB_OK "Fylura uninstall is incomplete after generated deletion began. Preview remains withdrawn; product files or metadata may remain." /SD IDOK
  Abort
FunctionEnd

Function un.ZCFinishUninstallLifecycle
  StrCpy $ZC_LIFECYCLE_UNINSTALL_STAGE ${ZC_LIFECYCLE_STAGE_COMPLETE}
  StrCpy $ZC_UNINSTALL_LIFECYCLE_STAGE ${ZC_LIFECYCLE_STAGE_COMPLETE}
  StrCpy $ZC_LIFECYCLE_UNINSTALL_RECOVERY_DONE 1
FunctionEnd

; Match the installed executable and raw REG_SZ before changing HKCU.
; Only normal uninstall calls this path. Upgrades keep the user's choice.
!define ZC_REG_ROOT_HKU -2147483645
!define ZC_WIN_E_ID "{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"
!define ZC_WIN_E_CLASS "Software\Classes\CLSID\${ZC_WIN_E_ID}"
!define ZC_WIN_E_COMMAND "${ZC_WIN_E_CLASS}\shell\opennewwindow\command"

!macro ZC_FOLDER_QUERY KEY NAME EXPECTED
  !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKCU} "${KEY}" "${NAME}" "${EXPECTED}" ${ZC_REG_STRING_SZ_ONLY}
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_UNKNOWN}
    Goto folder_cleanup_done
  ${EndIf}
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
    ; The raw helper checked REG_SZ, size and case-insensitive equality.
    ; Allow case variation only in the quoted executable, never its switches.
    StrCpy $R5 "${EXPECTED}"
    StrCpy $R6 $R5 1
    ${If} $R6 == '"'
      StrLen $R6 '"$INSTDIR\${MAINBINARYNAME}.exe"'
      StrCpy $R5 $R5 "" $R6
      StrCpy $ZC_REG_VALUE_DATA $ZC_REG_VALUE_DATA "" $R6
    ${EndIf}
    StrCmpS "$ZC_REG_VALUE_DATA" "$R5" +2
    StrCpy $ZC_REG_VALUE_STATE ${ZC_REG_VALUE_FOREIGN}
  ${EndIf}
!macroend

!macro ZC_REMOVE_OWNED_FOLDER_VALUE KEY NAME EXPECTED
  !insertmacro ZC_FOLDER_QUERY "${KEY}" "${NAME}" "${EXPECTED}"
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
    ClearErrors
    DeleteRegValue HKCU "${KEY}" "${NAME}"
    IfErrors folder_cleanup_done
    !insertmacro ZC_FOLDER_QUERY "${KEY}" "${NAME}" "${EXPECTED}"
    ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
      Goto folder_cleanup_done
    ${EndIf}
    StrCpy $R3 1
  ${EndIf}
!macroend

!macro ZC_RESTORE_FOLDER_VERB CLASS
  !insertmacro ZC_FOLDER_QUERY "Software\Classes\${CLASS}\shell\Fylura.open\command" "" "$R2"
  StrCpy $R1 $ZC_REG_VALUE_STATE
  ${If} $R1 != ${ZC_REG_VALUE_FOREIGN}
    !insertmacro ZC_REMOVE_OWNED_FOLDER_VALUE "Software\Classes\${CLASS}\shell" "" "Fylura.open"
  ${EndIf}
  ${If} $R1 == ${ZC_REG_VALUE_EXACT}
    !insertmacro ZC_REMOVE_OWNED_FOLDER_VALUE "Software\Classes\${CLASS}\shell\Fylura.open\command" "" "$R2"
    DeleteRegKey /ifempty HKCU "Software\Classes\${CLASS}\shell\Fylura.open\command"
    DeleteRegKey /ifempty HKCU "Software\Classes\${CLASS}\shell\Fylura.open"
  ${EndIf}
!macroend

!macro ZC_CHECK_LOADED_FOLDER_COMMAND KEY
  !insertmacro ZC_REG_QUERY_STRING_STATE ${ZC_REG_ROOT_HKU} "$R4\${KEY}" "" "$R2" ${ZC_REG_STRING_SZ_ONLY}
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_UNKNOWN}
    Goto folder_cleanup_done
  ${ElseIf} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
    MessageBox MB_ICONSTOP|MB_OK "Another account uses Fylura as its file manager. Restore File Explorer in that account's Fylura settings before uninstalling." /SD IDOK
    Goto folder_cleanup_done
  ${EndIf}
!macroend

Function un.ZCRestoreFyluraFolders
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  StrCpy $R3 0
  SetRegView 64
  StrCpy $R2 '"$INSTDIR\${MAINBINARYNAME}.exe" --fylura-open-folder "%1."'
  !insertmacro ZC_RESTORE_FOLDER_VERB "Directory"
  !insertmacro ZC_RESTORE_FOLDER_VERB "Drive"
  StrCpy $R2 '"$INSTDIR\${MAINBINARYNAME}.exe" --fylura-open-files'
  !insertmacro ZC_FOLDER_QUERY "${ZC_WIN_E_COMMAND}" "" "$R2"
  ${If} $ZC_REG_VALUE_STATE == ${ZC_REG_VALUE_EXACT}
    ; An empty delegate alone is never ownership evidence.
    !insertmacro ZC_REMOVE_OWNED_FOLDER_VALUE "${ZC_WIN_E_COMMAND}" "DelegateExecute" ""
    !insertmacro ZC_REMOVE_OWNED_FOLDER_VALUE "${ZC_WIN_E_COMMAND}" "" "$R2"
    DeleteRegKey /ifempty HKCU "${ZC_WIN_E_COMMAND}"
    DeleteRegKey /ifempty HKCU "${ZC_WIN_E_CLASS}\shell\opennewwindow"
    DeleteRegKey /ifempty HKCU "${ZC_WIN_E_CLASS}\shell"
    DeleteRegKey /ifempty HKCU "${ZC_WIN_E_CLASS}"
  ${EndIf}
  ; A per-machine uninstall can run as a different account from the desktop.
  ; After restoring HKCU, check all loaded user class hives read-only. Do not
  ; mount offline profiles or change another account's defaults (ADR-0019).
  StrCpy $R1 0
folder_check_loaded:
  !insertmacro ZC_REG_ENUM_KEY_STATE ${ZC_REG_ROOT_HKU} "" $R1
  ${If} $ZC_REG_ENUM_STATE == ${ZC_REG_ENUM_UNKNOWN}
    Goto folder_cleanup_done
  ${ElseIf} $ZC_REG_ENUM_STATE == ${ZC_REG_ENUM_END}
    StrCpy $ZC_UNINSTALL_STARTUP_CLEAN 1
    Goto folder_cleanup_done
  ${EndIf}
  IntOp $R1 $R1 + 1
  StrCpy $R4 $ZC_REG_ENUM_NAME 4
  StrCmp $R4 "S-1-" 0 folder_check_loaded
  StrCpy $R4 $ZC_REG_ENUM_NAME "" -8
  ${If} $R4 == "_Classes"
    StrCpy $R4 $ZC_REG_ENUM_NAME
  ${Else}
    StrCpy $R4 "$ZC_REG_ENUM_NAME\Software\Classes"
  ${EndIf}
  StrCpy $R2 '"$INSTDIR\${MAINBINARYNAME}.exe" --fylura-open-folder "%1."'
  !insertmacro ZC_CHECK_LOADED_FOLDER_COMMAND "Directory\shell\Fylura.open\command"
  !insertmacro ZC_CHECK_LOADED_FOLDER_COMMAND "Drive\shell\Fylura.open\command"
  StrCpy $R2 '"$INSTDIR\${MAINBINARYNAME}.exe" --fylura-open-files'
  !insertmacro ZC_CHECK_LOADED_FOLDER_COMMAND "CLSID\${ZC_WIN_E_ID}\shell\opennewwindow\command"
  Goto folder_check_loaded
folder_cleanup_done:
  ${If} $R3 == 1
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  ClearErrors
FunctionEnd

Function un.ZCRemoveFyluraStartup
  StrCpy $ZC_UNINSTALL_STARTUP_CLEAN 0
  SetRegView 64
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
  SetRegView 32
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
  SetRegView 64
  ClearErrors

  ; Confirm both values are absent in both registry views before reporting a
  ; complete uninstall. These exact Fylura names are the only values touched.
  !insertmacro ZC_REG_QUERY_STRING_STATE_VIEW ${ZC_REG_ROOT_HKCU} "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" "" ${ZC_REG_STRING_SZ_ONLY} ${ZC_REG_KEY_READ_64}
  ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
    Goto fylura_startup_cleanup_done
  ${EndIf}
  !insertmacro ZC_REG_QUERY_STRING_STATE_VIEW ${ZC_REG_ROOT_HKCU} "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}" "" ${ZC_REG_STRING_SZ_ONLY} ${ZC_REG_KEY_READ_64}
  ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
    Goto fylura_startup_cleanup_done
  ${EndIf}
  !insertmacro ZC_REG_QUERY_STRING_STATE_VIEW ${ZC_REG_ROOT_HKCU} "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" "" ${ZC_REG_STRING_SZ_ONLY} ${ZC_REG_KEY_READ_32}
  ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
    Goto fylura_startup_cleanup_done
  ${EndIf}
  !insertmacro ZC_REG_QUERY_STRING_STATE_VIEW ${ZC_REG_ROOT_HKCU} "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}" "" ${ZC_REG_STRING_SZ_ONLY} ${ZC_REG_KEY_READ_32}
  ${If} $ZC_REG_VALUE_STATE != ${ZC_REG_VALUE_ABSENT}
    Goto fylura_startup_cleanup_done
  ${EndIf}
  Call un.ZCRestoreFyluraFolders
fylura_startup_cleanup_done:
FunctionEnd
