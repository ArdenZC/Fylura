import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { makeTranslator } from "../src/i18n";
import type { OperationLog } from "../src/types/domain";
import { HistoryInspector } from "../src/views/history/HistoryInspector";
import { groupOperationLogs } from "../src/views/history/historyModel";

const t = makeTranslator("en");
function render(source: boolean, permanentDeleteAvailable?: boolean) {
  const log = {
    id: "review", operation_type: "move", status: "manual_review", created_at: "1700000000000",
    path_before: "C:/docs/a", path_after: "C:/docs/b", source_path: "C:/docs/a", target_path: "C:/docs/b",
    ...(source
      ? { operation_phase: "source_cleanup_pending", source_claim_path: "C:/docs/claim" }
      : { restore_status: "manual_review", restore_claim_path: "C:/docs/claim" }),
  } as OperationLog;
  return renderToStaticMarkup(
    <HistoryInspector batch={groupOperationLogs([log])[0]} selectedIds={new Set()}
      onToggle={() => undefined} onRecoveryAction={async () => undefined}
      permanentDeleteAvailable={permanentDeleteAvailable} t={t} />
  );
}

describe("manual review capability boundary", () => {
  it.each([false, undefined])("offers only preservation when quarantine is %s", (available) => {
    for (const source of [true, false]) {
      const html = render(source, available);
      expect(html).toContain(t("historyRecoveryKeepBoth"));
      expect(html).toContain(t("historyRecoveryMove"));
      expect(html).not.toContain(t("historyRecoveryRetryCleanup"));
      expect(html).not.toContain(t("historyRecoveryDelete"));
      expect(html).toContain(t(source ? "historyRecoverySourcePreserveDesc" : "historyRecoveryPreserveDesc"));
    }
  });
  it("keeps supported actions scoped to the claim type", () => {
    expect(render(true, true)).toContain(t("historyRecoveryRetryCleanup"));
    expect(render(false, true)).not.toContain(t("historyRecoveryRetryCleanup"));
    expect(render(false, true)).toContain(t("historyRecoveryDelete"));
  });
});
