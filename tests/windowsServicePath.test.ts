import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { buildFyluraNsisTemplate } from "../scripts/prepareWindowsNsisLifecycleTemplate.mjs";

const read = (file: string) =>
  fs.readFileSync(path.resolve(import.meta.dirname, "../src-tauri/windows", file), "utf8")
    .replace(/\r\n/g, "\n");

describe("machine service installation path", () => {
  it("checks the directory before using it, including passive upgrades and full cleanup", () => {
    const template = buildFyluraNsisTemplate(read("tauri-2.11.2-installer.upstream.nsi"));
    expect(template).toContain('Section Install\n  !insertmacro ZC_REQUIRE_SERVICE_PATH "" "$INSTDIR" "prepare"\n  ClearErrors\n  SetOutPath $INSTDIR');
    const previous = template.slice(template.indexOf("reinst_uninstall:"), template.indexOf("BringToFront", template.indexOf("reinst_uninstall:")));
    expect(previous).toContain("$R1 != '\"$4\\uninstall.exe\"'");
    expect(previous).toMatch(/ZC_REQUIRE_SERVICE_PATH "" "\$4" "previous"[\s\S]*?ExecWait '\$R1' \$0/);
    expect(template).toMatch(/ZC_REQUIRE_SERVICE_PATH "un\." "\$INSTDIR" "previous"\s+\$\{EndIf}\s+Call un\.ZCPrepareUninstallLifecycleFinal/);
    expect(template).toContain("!insertmacro ZC_SERVICE_PATH_LOCALIZE");
  });

  it("revalidates the installed tree before creating or starting the service, including rollback", () => {
    const hooks = read("installer-hooks.nsh");
    const calls = Array.from(hooks.matchAll(/sc\.exe" (?:create|start) /g));
    expect(calls).toHaveLength(4);
    for (const call of calls) {
      const block = hooks.slice(0, call.index).split("FunctionEnd").at(-1)!;
      const prefix = block.includes("Function un.") ? "un." : "";
      expect(block).toContain('ZC_CHECK_SERVICE_PATH "' + prefix + '" "$INSTDIR" "service"');
      expect(block.slice(block.lastIndexOf("ZC_CHECK_SERVICE_PATH"))).toContain("$ZC_PATH_OK");
    }
    const final = read("installer-lifecycle-final.nsh");
    expect(final).toContain('ZC_CHECK_SERVICE_PATH "" "$INSTDIR" "service"');
    const policy = read("service-path-authority.nsh");
    expect(policy).toContain("GetSecurityInfo(");
    expect(policy).toContain("GetFinalPathNameByHandleW");
    expect(policy).not.toMatch(/SetSecurityInfo|SetNamedSecurityInfo|icacls|takeown/i);
  });
});
