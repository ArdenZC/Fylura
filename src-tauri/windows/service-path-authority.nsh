; Read-only validation of the actual service installation tree. Never repair
; permissions on a user-selected directory or execute a helper from that tree.
!ifndef FYLURA_SERVICE_PATH_NSH
!define FYLURA_SERVICE_PATH_NSH
!include "LogicLib.nsh"
!ifndef IntPtrCmp
!define IntPtrCmp IntCmp
!endif

Var ZC_PATH_OK
Var ZC_PATH_ROOT
Var ZC_PATH_MODE
Var ZC_PATH_ROLE
Var ZC_PATH_LEFT
Var ZC_PATH_ERROR

; Reject DELETE, WRITE_DAC, WRITE_OWNER, generic write/all, delete-child and
; attribute/EA writes. Sibling creation alone cannot replace an existing child.
; At the payload itself reject write-data/add-file and append/add-subdir too.
!define ZC_ANCESTOR_WRITES 0x500D0150
!define ZC_PAYLOAD_WRITES  0x500D0156

!macro ZC_CHECK_SERVICE_PATH PREFIX ROOT MODE
  StrCpy $ZC_PATH_ROOT "${ROOT}"
  StrCpy $ZC_PATH_MODE "${MODE}"
  Call ${PREFIX}ZCCheckServicePath
!macroend

LangString ZCServicePathDenied 1033 "Fylura cannot verify that the installation folder, its parents and program files are protected. Use a dedicated administrator-controlled folder under Program Files. For an existing installation, ask an administrator to check its permissions and links."
!macro ZC_SERVICE_PATH_LOCALIZE
!ifdef LANG_SIMPCHINESE
LangString ZCServicePathDenied ${LANG_SIMPCHINESE} "无法确认安装目录、上级目录及程序文件受到保护。请选择 Program Files 下由管理员管理的独立文件夹。如已安装，请让管理员检查目录权限及链接。"
!endif
!macroend

!macro ZC_REQUIRE_SERVICE_PATH PREFIX ROOT MODE
  !insertmacro ZC_CHECK_SERVICE_PATH "${PREFIX}" "${ROOT}" "${MODE}"
  ${If} $ZC_PATH_OK != 1
    MessageBox MB_ICONSTOP|MB_OK "$(ZCServicePathDenied)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
!macroend

!macro ZC_SERVICE_PATH_FUNCTIONS PREFIX

; Input $7 is a SID. Return its string in $9 without localized names.
Function ${PREFIX}ZCServiceTrustee
  StrCpy $9 ""
  System::Call 'advapi32::IsValidSid(p r7) i.r8'
  StrCmp $8 1 0 done
  System::Call 'advapi32::ConvertSidToStringSidW(p r7, *p .r8) i.r9'
  StrCmp $9 1 0 done
  System::Call 'kernel32::lstrcpynW(w .r9, p r8, i 192) p'
  System::Call 'kernel32::LocalFree(p r8)'
  StrCmp $9 "S-1-5-18" trusted
  StrCmp $9 "S-1-5-32-544" trusted
  ; NT SERVICE\TrustedInstaller
  StrCmp $9 "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464" trusted done
trusted:
  StrCpy $9 "trusted"
done:
FunctionEnd

; Input $1 = owner, $2 = DACL. Only ordinary allow/deny ACEs are admitted.
; Treat an unsafe allow as unsafe regardless of a preceding deny. Untrusted
; write grants, callback/object ACEs and unreadable/null DACLs never grant trust.
Function ${PREFIX}ZCCheckServiceAcl
  StrCpy $ZC_PATH_OK 0
  StrCmp $1 0 done
  StrCmp $2 0 done
  StrCpy $7 $1
  Call ${PREFIX}ZCServiceTrustee
  StrCmp $9 "trusted" 0 done
  System::Call 'advapi32::IsValidAcl(p r2) i.r4'
  StrCmp $4 1 0 done
  ; ACL.AceCount is a WORD at offset four. $0 and $3 stay owned by caller.
  System::Call '*$2(&i2, &i2, &i2 .r4)'
next:
  IntCmp $4 0 accepted done
  IntOp $4 $4 - 1
  System::Call 'advapi32::GetAce(p r2, i r4, *p .r5) i.r6'
  StrCmp $6 1 0 done
  System::Call '*$5(&i1 .r6, &i1 .r7, &i2 .r8, i .r9)'
  StrCmp $6 1 next
  StrCmp $6 0 0 done
  IntCmp $8 16 +1 done
  IntOp $6 $7 & 8
  ${If} $ZC_PATH_ROLE == "ancestor"
    StrCmp $6 0 0 next
    IntOp $9 $9 & ${ZC_ANCESTOR_WRITES}
  ${Else}
    IntOp $9 $9 & ${ZC_PAYLOAD_WRITES}
  ${EndIf}
  StrCmp $9 0 next
  ; ACCESS_ALLOWED_ACE.SidStart follows the ACE_HEADER and ACCESS_MASK.
  System::Int64Op $5 + 8
  Pop $7
  Call ${PREFIX}ZCServiceTrustee
  StrCmp $9 "trusted" next
  ; The inherit-only CREATOR OWNER placeholder on Program Files is
  ; materialized on children. Every actual owner is checked independently.
  StrCmp $6 8 0 done
  StrCmp $9 "S-1-3-0" next done
accepted:
  StrCpy $ZC_PATH_OK 1
done:
FunctionEnd

; Input $R0 = absolute path, $ZC_PATH_ROLE = ancestor, directory or file.
; Open the leaf itself. Ancestors were verified in drive-to-leaf order.
Function ${PREFIX}ZCCheckServiceObject
  StrCpy $ZC_PATH_OK 0
  StrCpy $ZC_PATH_ERROR 0
  ; READ_CONTROL | FILE_READ_ATTRIBUTES, share all, OPEN_EXISTING,
  ; FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS.
  System::Call 'kernel32::CreateFileW(w R0, i 0x20080, i 7, p 0, i 3, i 0x02200000, p 0) p.r0 ?e'
  Pop $1
  ${IntPtrCmp} $0 -1 missing +1 +1
  ; Reject redirected, short-name, aliased and ambiguous spellings.
  System::Call 'kernel32::GetFinalPathNameByHandleW(p r0, w .r4, i ${NSIS_MAX_STRLEN}, i 0) i.r5'
  IntCmp $5 0 close close
  IntCmp $5 ${NSIS_MAX_STRLEN} close +1 close
  StrCmp $4 "\\?\$R0" 0 close
  System::Alloc 52
  Pop $4
  StrCmp $4 0 close
  System::Call 'kernel32::GetFileInformationByHandle(p r0, p r4) i.r5'
  ${If} $5 != 0
    ; BY_HANDLE_FILE_INFORMATION attributes and nNumberOfLinks.
    System::Call '*$4(i .r6, i, i, i, i, i, i, i, i, i, i .r7)'
  ${EndIf}
  System::Free $4
  StrCmp $5 0 close
  IntOp $6 $6 & 0x410
  ${If} $ZC_PATH_ROLE == "file"
    StrCmp $6 0 0 close
    StrCmp $7 1 0 close
  ${Else}
    StrCmp $6 16 0 close
  ${EndIf}
  ; SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
  System::Call 'advapi32::GetSecurityInfo(p r0, i 1, i 5, *p .r1, p 0, *p .r2, p 0, *p .r3) i.r4'
  StrCmp $4 0 0 close
  StrCmp $3 0 close
  Call ${PREFIX}ZCCheckServiceAcl
  System::Call 'kernel32::LocalFree(p r3)'
close:
  System::Call 'kernel32::CloseHandle(p r0) i.r1'
  StrCmp $1 1 done
  StrCpy $ZC_PATH_OK 0
  Goto done
missing:
  StrCpy $ZC_PATH_ERROR $1
done:
FunctionEnd

; Enumerate actual children (including hidden files) rather than assuming the
; executable is the only loadable code. Bound the walk and fail on incomplete
; enumeration. The installer does not change any ACLs.
Function ${PREFIX}ZCCheckServiceContents
  System::Store "s"
  StrCpy $ZC_PATH_OK 0
  IntCmp $R6 8 done +1 done
  IntOp $R6 $R6 + 1
  StrCpy $R1 "$R0\*"
  System::Alloc 592
  Pop $R2
  StrCmp $R2 0 done
  System::Call 'kernel32::FindFirstFileW(w R1, p R2) p.R3 ?e'
  Pop $R4
  ${IntPtrCmp} $R3 -1 empty +1 +1
  ; WIN32_FIND_DATAW.cFileName is at byte offset 44.
  System::Int64Op $R2 + 44
  Pop $R5
  StrCpy $R7 $R0
entry:
  System::Call 'kernel32::lstrcpynW(w .R8, p R5, i 260) p'
  StrCmp $R8 "." next
  StrCmp $R8 ".." next
  StrCmp $R8 "" failed
  IntOp $ZC_PATH_LEFT $ZC_PATH_LEFT - 1
  IntCmp $ZC_PATH_LEFT 0 +1 failed
  StrCpy $R0 "$R7\$R8"
  StrLen $R9 $R0
  IntCmp $R9 260 failed +1 failed
  System::Call '*$R2(i .r0)'
  IntOp $0 $0 & 16
  StrCpy $ZC_PATH_ROLE "file"
  StrCmp $0 0 +2
  StrCpy $ZC_PATH_ROLE "directory"
  Call ${PREFIX}ZCCheckServiceObject
  StrCmp $ZC_PATH_OK 1 0 failed
  ${If} $ZC_PATH_ROLE == "directory"
    Call ${PREFIX}ZCCheckServiceContents
    StrCmp $ZC_PATH_OK 1 0 failed
  ${EndIf}
next:
  System::Call 'kernel32::FindNextFileW(p R3, p R2) i.r0 ?e'
  Pop $R4
  StrCmp $0 0 0 entry
  StrCmp $R4 18 0 failed
  StrCpy $ZC_PATH_OK 1
  Goto close
failed:
  StrCpy $ZC_PATH_OK 0
close:
  System::Call 'kernel32::FindClose(p R3) i.r0'
  StrCmp $0 1 free
  StrCpy $ZC_PATH_OK 0
  Goto free
empty:
  StrCmp $R4 2 0 free
  StrCpy $ZC_PATH_OK 1
free:
  System::Free $R2
done:
  System::Store "l"
FunctionEnd

Function ${PREFIX}ZCCheckServicePath
  System::Store "s"
  StrCpy $ZC_PATH_OK 0
  StrCpy $R1 $ZC_PATH_ROOT
  StrLen $R2 $R1
  IntCmp $R2 3 done done
  IntCmp $R2 248 done +1 done
  StrCpy $R0 $R1 2 1
  StrCmp $R0 ":\" 0 done
  System::Call 'kernel32::GetFullPathNameW(w R1, i ${NSIS_MAX_STRLEN}, w .R0, p 0) i.r0'
  StrCmp $0 $R2 0 done
  StrCmp $R0 $R1 0 done
  StrCpy $R0 $R1 3
  System::Call 'kernel32::GetDriveTypeW(w R0) i.r0'
  StrCmp $0 3 0 done
  StrCpy $ZC_PATH_ROLE "ancestor"
  Call ${PREFIX}ZCCheckServiceObject
  StrCmp $ZC_PATH_OK 1 0 done
  StrCpy $R3 3
part:
  StrCpy $ZC_PATH_OK 0
  StrCpy $R4 $R1 1 $R3
  StrCmp $R4 "" done
  StrCmp $R4 "\" done
scan:
  StrCpy $R4 $R1 1 $R3
  StrCmp $R4 ":" done
  StrCmp $R4 "\" check
  StrCmp $R4 "" check
  IntOp $R3 $R3 + 1
  Goto scan
check:
  StrCpy $R0 $R1 $R3
  StrCmp $R3 $R2 0 +2
  StrCpy $ZC_PATH_ROLE "directory"
  Call ${PREFIX}ZCCheckServiceObject
  ${If} $ZC_PATH_OK != 1
    ; Only an absent component under an already validated parent is
    ; creatable. A collision, sharing violation or access error fails closed.
    StrCmp $ZC_PATH_MODE "prepare" 0 done
    StrCmp $ZC_PATH_ERROR 2 0 done
    System::Call 'kernel32::CreateDirectoryW(w R0, p 0) i.r0'
    StrCmp $0 1 0 done
    Call ${PREFIX}ZCCheckServiceObject
    StrCmp $ZC_PATH_OK 1 0 done
  ${EndIf}
  StrCmp $R3 $R2 payload
  IntOp $R3 $R3 + 1
  Goto part
payload:
  StrCpy $R6 0
  StrCpy $ZC_PATH_LEFT 4096
  Call ${PREFIX}ZCCheckServiceContents
  StrCmp $ZC_PATH_OK 1 0 done
  ${If} $ZC_PATH_MODE == "service"
    StrCpy $ZC_PATH_ROLE "file"
    StrCpy $R0 "$R1\$ZC_MAIN_BINARY_FILENAME"
    Call ${PREFIX}ZCCheckServiceObject
  ${ElseIf} $ZC_PATH_MODE == "previous"
    StrCpy $ZC_PATH_ROLE "file"
    StrCpy $R0 "$R1\uninstall.exe"
    Call ${PREFIX}ZCCheckServiceObject
  ${EndIf}
done:
  System::Store "l"
FunctionEnd
!macroend

!insertmacro ZC_SERVICE_PATH_FUNCTIONS ""
!insertmacro ZC_SERVICE_PATH_FUNCTIONS "un."

!endif
