; Repair admission only. Tauri 2.11.2 computes floor(sum(payload bytes)/1024)
; and the installer adds the uninstaller size in KiB separately. The incoming
; build's estimate is valid for its own writes, not a different installed build.
; Measure only the four fixed destinations. Never count unrelated local files.
!macro ZC_ADD_PAYLOAD_FILE PATH
  System::Call 'kernel32::GetFileAttributesW(w "${PATH}") i.r1'
  IntOp $1 $1 & 0x410 ; directory, reparse point or INVALID_FILE_ATTRIBUTES
  StrCmp $1 0 0 zc_payload_done
  ClearErrors
  FileOpen $1 "${PATH}" r
  IfErrors zc_payload_done
  System::Call 'kernel32::GetFileSize(p r1, *i .r3) i.r2'
  FileClose $1
  StrCmp $3 0 0 zc_payload_done
  IntCmp $2 0 zc_payload_done zc_payload_done 0
  IntOp $0 $0 + $2
  IntCmp $0 0 zc_payload_done zc_payload_done 0
!macroend

; Q01 (09e29498) bundled two copies of the Shell helper at the same path.
; The overwritten copy cannot be measured after installation. Only the
; measured Q01 layout and the exact uninstaller that wrote its ARP record
; qualify for the additional 2,327 KiB. Do not infer it from the registry.
; Remove this compatibility case when the pre-#656 build is no longer supported.
!define ZC_Q01_INSTALLED_KIB 46393
!define ZC_Q01_BUNDLED_KIB 48720
!define ZC_Q01_UNINSTALL_BYTES 179280
!define ZC_Q01_UNINSTALL_SHA256 "576E5FB9684EDAB7B094178E5E293801DD9A18F4AEABAF8BB90B78978FF8B20F"
Function ZCCheckQ01Uninstaller
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\uninstall.exe") i.r1'
  IntOp $1 $1 & 0x410
  StrCmp $1 0 0 zc_q01_return
  ClearErrors
  FileOpen $1 "$INSTDIR\uninstall.exe" r
  IfErrors zc_q01_return
  System::Call 'kernel32::GetFileSize(p r1, *i .r3) i.r2'
  StrCmp $3 0 0 zc_q01_close
  StrCmp $2 ${ZC_Q01_UNINSTALL_BYTES} 0 zc_q01_close
  System::Alloc ${ZC_Q01_UNINSTALL_BYTES}
  Pop $3
  StrCmp $3 0 zc_q01_close
  System::Call 'kernel32::ReadFile(p r1, p r3, i ${ZC_Q01_UNINSTALL_BYTES}, *i .r4, p 0) i.r2'
  StrCmp $2 1 0 zc_q01_free
  StrCmp $4 ${ZC_Q01_UNINSTALL_BYTES} 0 zc_q01_free
  System::Alloc 32
  Pop $4
  StrCmp $4 0 zc_q01_free
  StrCpy $5 32
  System::Call 'crypt32::CryptHashCertificate2(w "SHA256", i 0, p 0, p r3, i ${ZC_Q01_UNINSTALL_BYTES}, p r4, *i r5r5) i.r2'
  StrCmp $2 1 0 zc_q01_free_hash
  StrCmp $5 32 0 zc_q01_free_hash
  StrCpy $5 65
  ; CRYPT_STRING_HEXRAW | CRYPT_STRING_NOCRLF
  System::Call 'crypt32::CryptBinaryToStringW(p r4, i 32, i 0x4000000C, w .r6, *i r5) i.r2'
  StrCmp $2 1 0 zc_q01_free_hash
  StrCmp $6 "${ZC_Q01_UNINSTALL_SHA256}" 0 zc_q01_free_hash
  StrCpy $0 ${ZC_Q01_BUNDLED_KIB}
zc_q01_free_hash:
  System::Free $4
zc_q01_free:
  System::Free $3
zc_q01_close:
  FileClose $1
zc_q01_return:
FunctionEnd

Function ZCResolveInstalledPayloadSize
  ; On an incomplete installation retain the original exact same-build repair
  ; check. No failure here can turn an absent or wrong-type DWORD into a match.
  StrCpy $0 0
  !insertmacro ZC_ADD_PAYLOAD_FILE "$INSTDIR\$ZC_MAIN_BINARY_FILENAME"
  !insertmacro ZC_ADD_PAYLOAD_FILE "$INSTDIR\fylura-shell-menu-helper.exe"
  !insertmacro ZC_ADD_PAYLOAD_FILE "${ZC_PREVIEW_INSTALLED_DLL}"
  !insertmacro ZC_ADD_PAYLOAD_FILE "$INSTDIR\Uninstall Fylura Data.command"
  IntOp $0 $0 / 1024
  ${If} $0 == ${ZC_Q01_INSTALLED_KIB}
    Call ZCCheckQ01Uninstaller
  ${EndIf}
  ; Keep the uninstaller's separately rounded contribution from GetSize.
  IntOp $ZC_EXPECTED_ESTIMATED_SIZE $ZC_EXPECTED_ESTIMATED_SIZE - ${ESTIMATEDSIZE}
  IntOp $ZC_EXPECTED_ESTIMATED_SIZE $ZC_EXPECTED_ESTIMATED_SIZE + $0
zc_payload_done:
  ClearErrors
FunctionEnd
