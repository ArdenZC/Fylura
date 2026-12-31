; Pure access-policy tests. Synthetic descriptors only, no elevation, SCM,
; registration, installation, ACL changes or user files.
Unicode true
RequestExecutionLevel user
SilentInstall silent
AutoCloseWindow true
Name "Fylura service path policy test"
OutFile "${TEST_OUTFILE}"
Var ZC_MAIN_BINARY_FILENAME
!include "${SERVICE_PATH_AUTHORITY}"

!macro CheckAcl NUMBER ROLE SDDL EXPECTED
  StrCpy $ZC_PATH_ROLE "${ROLE}"
  System::Call 'advapi32::ConvertStringSecurityDescriptorToSecurityDescriptorW(w "${SDDL}", i 1, *p .r3, p 0) i.r4'
  StrCmp $4 1 +2
  Goto fixture_failed
  System::Call 'advapi32::GetSecurityDescriptorOwner(p r3, *p .r1, *i .r4) i.r5'
  StrCmp $5 1 +2
  Goto fixture_failed
  System::Call 'advapi32::GetSecurityDescriptorDacl(p r3, *i .r4, *p .r2, *i .r5) i.r6'
  StrCmp $6 1 +2
  Goto fixture_failed
  Call ZCCheckServiceAcl
  System::Call 'kernel32::LocalFree(p r3)'
  ${If} $ZC_PATH_OK != ${EXPECTED}
    SetErrorLevel ${NUMBER}
    Quit
  ${EndIf}
!macroend
Section
  StrCpy $ZC_MAIN_BINARY_FILENAME "fylura.exe"
  !insertmacro CheckAcl 11 "directory" "O:BAD:(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;BU)(A;OICIIO;GA;;;CO)" 1
  !insertmacro CheckAcl 12 "file" "O:SYD:(A;;FA;;;SY)(A;;FRFX;;;AU)" 1
  !insertmacro CheckAcl 13 "directory" "O:BUD:(A;;FA;;;SY)" 0
  !insertmacro CheckAcl 14 "directory" "O:BAD:(A;;GW;;;BU)" 0
  !insertmacro CheckAcl 15 "file" "O:BAD:(A;;0x2;;;WD)" 0
  !insertmacro CheckAcl 16 "ancestor" "O:BAD:(A;;0x40;;;BU)" 0
  !insertmacro CheckAcl 17 "ancestor" "O:BAD:(A;;0x04;;;AU)(A;OIIO;GA;;;CO)" 1
  !insertmacro CheckAcl 18 "directory" "O:BAD:(A;;0x04;;;AU)" 0
  !insertmacro CheckAcl 19 "directory" "O:SYD:(A;OIIO;GW;;;WD)" 0
  !insertmacro CheckAcl 20 "file" "O:BAD:(A;;WD;;;BU)" 0
  !insertmacro CheckAcl 21 "file" "O:BAD:(A;;WO;;;S-1-5-21-3-4-5-1001)" 0
  !insertmacro CheckAcl 22 "file" "O:SYD:(D;;GW;;;BU)(A;;GW;;;BU)" 0
  !insertmacro CheckAcl 23 "ancestor" "O:BAD:(A;;SD;;;BU)" 0
  !insertmacro CheckAcl 24 "file" "O:S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464D:(A;;FA;;;BA)(A;;FRFX;;;BU)" 1
  !insertmacro CheckAcl 25 "directory" "O:BAD:(A;;GA;;;CO)" 0
  !insertmacro CheckAcl 26 "file" "O:SYD:(A;;GA;;;WD)" 0
  !insertmacro CheckAcl 27 "file" "O:SYD:(A;;GA;;;S-1-5-21-1-2-3-1234)" 0
  StrCpy $2 0
  Call ZCCheckServiceAcl
  StrCmp $ZC_PATH_OK 0 +2
  Goto fixture_failed
  StrCpy $0 "untouched"
  StrCpy $R0 "saved"
  !insertmacro ZC_CHECK_SERVICE_PATH "" "C:\" "service"
  StrCmp $ZC_PATH_OK 0 +2
  Goto fixture_failed
  StrCmp $0 "untouched" +2
  Goto fixture_failed
  StrCmp $R0 "saved" +2
  Goto fixture_failed
  !insertmacro ZC_CHECK_SERVICE_PATH "" "\\server\share\Fylura" "service"
  StrCmp $ZC_PATH_OK 0 +2
  Goto fixture_failed
  SetErrorLevel 0
  Quit
fixture_failed:
  SetErrorLevel 99
  Quit
SectionEnd
