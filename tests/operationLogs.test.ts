import { describe, expect, it } from "vitest";
import type { OperationLog } from "../src/types/domain";
import { MAX_LOGS, mergeOperationLogs } from "../src/store/useOperationQueueStore";

describe("mergeOperationLogs", () => {
  it("keeps current session logs before persisted logs", () => {
    const persisted = [operationLog("persisted")];
    const current = [operationLog("current")];

    const merged = mergeOperationLogs(persisted, current);

    expect(merged.map((log) => log.id)).toEqual(["current", "persisted"]);
  });

  it("deduplicates logs by id with the latest persisted restore state winning", () => {
    const persisted = [{ ...operationLog("same-id", "persisted/path.txt"), restore_status: "restored" as const, can_restore: false }];
    const current = [operationLog("same-id", "current/path.txt")];

    const merged = mergeOperationLogs(persisted, current);

    expect(merged).toHaveLength(1);
    expect(merged[0]).toEqual(persisted[0]);
  });

  it("retains new durable outcomes when refreshing a full history", () => {
    const now = Date.UTC(2026, 11, 31, 23, 59, 59);
    const current = Array.from({ length: MAX_LOGS }, (_, index) => ({
      ...operationLog(`older-${index}`), created_at: String(now - index)
    }));
    const review = { ...operationLog("review"), created_at: String(now + 2), status: "manual_review" as const, can_restore: false };
    const restorable = { ...operationLog("restorable"), created_at: String(now + 1) };
    const persisted = [review, restorable, ...current.slice(0, MAX_LOGS - 2)];

    const merged = mergeOperationLogs(persisted, current);

    expect(merged).toHaveLength(MAX_LOGS);
    expect(merged).toContain(review);
    expect(merged).toContain(restorable);
    expect(merged).not.toContain(current[MAX_LOGS - 1]);
    expect(merged).not.toContain(current[MAX_LOGS - 2]);
  });

  it("compares ISO and epoch times at the cap without losing newer session-only logs", () => {
    const now = Date.UTC(2027, 0, 1);
    const session = { ...operationLog("session"), created_at: new Date(now + 1).toISOString() };
    const persisted = Array.from({ length: MAX_LOGS }, (_, index) => ({
      ...operationLog(`persisted-${index}`), created_at: String(now - index)
    }));
    const stale = { ...operationLog("stale"), created_at: new Date(now - MAX_LOGS).toISOString() };

    const merged = mergeOperationLogs(persisted, [stale, session]);

    expect(merged).toHaveLength(MAX_LOGS);
    expect(merged).toContain(session);
    expect(merged).toContain(persisted[MAX_LOGS - 2]);
    expect(merged).not.toContain(stale);
  });

  it("does not exceed the maximum retained logs", () => {
    const persisted = Array.from({ length: MAX_LOGS + 5 }, (_, index) =>
      operationLog(`persisted-${index}`)
    );

    const merged = mergeOperationLogs(persisted, []);

    expect(merged).toHaveLength(MAX_LOGS);
  });
});

function operationLog(id: string, pathAfter = `${id}.txt`): OperationLog {
  return {
    id,
    batch_id: "batch",
    operation_type: "move",
    source_path: "source.txt",
    target_path: pathAfter,
    old_name: "source.txt",
    new_name: pathAfter,
    status: "success",
    error_message: null,
    created_at: "1900000000000",
    can_undo: true,
    path_before: "source.txt",
    path_after: pathAfter,
    name_before: "source.txt",
    name_after: pathAfter,
    can_restore: true,
    restored_at: null,
    restore_status: "not_restored",
    restore_error: null
  };
}
