import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CleanupRestorePreview, CleanupRestoreResult, CleanupTrashItem } from "../src/types/domain";

const api = vi.hoisted(() => ({
  previewRestoreCleanupTrash: vi.fn(),
  restoreCleanupTrashItems: vi.fn(),
  onCleanupRestoreProgress: vi.fn(),
  getOperationLogs: vi.fn()
}));

vi.mock("../src/api/tauriApi", () => ({ tauriApi: api }));

import { useFileLibraryStore } from "../src/store/useFileLibraryStore";
import { useOperationQueueStore } from "../src/store/useOperationQueueStore";
import { useAppStore } from "../src/store/useAppStore";

function item(id: string, batchId = "batch-1"): CleanupTrashItem {
  return {
    id,
    batchId,
    originalPath: `C:/before/${id}.txt`,
    trashPath: `C:/.zen-canvas-trash/${id}.txt`,
    name: `${id}.txt`,
    size: 1,
    movedAt: "1710000000000",
    restoredAt: null,
    status: "moved",
    message: null
  };
}

function preview(items: CleanupTrashItem[], canRestore = true): CleanupRestorePreview {
  return {
    batchId: items[0]?.batchId ?? "batch-1",
    items: items.map((current) => ({ ...current, canRestore, blockingReason: canRestore ? null : "conflict" }))
  };
}

const successResult: CleanupRestoreResult = {
  restored: 2,
  conflicts: 0,
  missing: 0,
  failed: 0,
  canceled: 0,
  logs: []
};

describe("cleanup restore confirmation intent", () => {
  const first = item("first");
  const second = item("second");

  beforeEach(() => {
    api.previewRestoreCleanupTrash.mockReset();
    api.restoreCleanupTrashItems.mockReset();
    api.onCleanupRestoreProgress.mockReset().mockResolvedValue(() => undefined);
    useAppStore.setState({ language: "zh", showError: vi.fn(), showSuccess: vi.fn() });
    api.getOperationLogs.mockReset().mockResolvedValue([]);
    useFileLibraryStore.setState({ refresh: vi.fn(async () => undefined) });
    useOperationQueueStore.setState({
      restoreIntent: null,
      cleanupRestoreError: "",
      restoreTechnicalError: "",
      cleanupRestoreResult: null,
      cleanupRestoreProgress: null,
      cleanupRestoreJobId: null,
      lastRestoreSummary: null
    });
  });

  it("rechecks selected batches one at a time and stops scheduling when confirmation expires", async () => {
    const other = item("other", "batch-2");
    let resume!: () => void;
    const holdFirst = () => new Promise<CleanupRestorePreview>((resolve) => {
      resume = () => resolve(preview([first]));
    });
    api.previewRestoreCleanupTrash.mockImplementationOnce(holdFirst)
      .mockResolvedValueOnce(preview([other]))
      .mockImplementationOnce(holdFirst);
    const queue = useOperationQueueStore.getState();
    const preparing = queue.prepareCleanupRestoreIntent([first, other]);
    expect(api.previewRestoreCleanupTrash.mock.calls).toEqual([[first.batchId]]);
    resume();
    const intent = await preparing;
    expect(intent?.allowedIds).toEqual(new Set([first.id, other.id]));
    const confirming = queue.confirmCleanupRestore(intent!.sessionId);
    expect(api.previewRestoreCleanupTrash.mock.calls).toEqual([[first.batchId], [other.batchId], [first.batchId]]);
    queue.invalidateRestoreIntent();
    resume();
    expect((await confirming).status).toBe("rejected");
    expect(api.previewRestoreCleanupTrash).toHaveBeenCalledTimes(3);
    expect(api.restoreCleanupTrashItems).not.toHaveBeenCalled();
  });

  it("rejects a preview for the wrong batch even when it returns an expected item ID", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValueOnce(preview([item(first.id, "wrong")]));
    expect(await useOperationQueueStore.getState().prepareCleanupRestoreIntent([first])).toBeNull();
    expect(useOperationQueueStore.getState().restoreIntent).toBeNull();
  });

  it("cannot restore after dismissal while the native progress listener is pending", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValue(preview([first]));
    const queue = useOperationQueueStore.getState();
    const intent = await queue.prepareCleanupRestoreIntent([first]);
    const unlisten = vi.fn();
    let resume!: () => void;
    api.onCleanupRestoreProgress.mockImplementationOnce(() => new Promise((resolve) => {
      resume = () => resolve(unlisten);
    }));
    const pending = queue.confirmCleanupRestore(intent!.sessionId);
    await vi.waitFor(() => expect(api.onCleanupRestoreProgress).toHaveBeenCalledOnce());
    queue.invalidateRestoreIntent();
    resume();
    expect((await pending).status).toBe("rejected");
    expect(api.restoreCleanupTrashItems).not.toHaveBeenCalled();
    expect(unlisten).toHaveBeenCalledOnce();
    expect(useOperationQueueStore.getState().cleanupRestoreJobId).toBeNull();
  });

  it("rejects a repeated click before both previews resolve", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValue(preview([first, second]));
    api.restoreCleanupTrashItems.mockResolvedValue(successResult);
    const queue = useOperationQueueStore.getState();
    const intent = await queue.prepareCleanupRestoreIntent([first, second]);
    const outcomes = await Promise.all([queue.confirmCleanupRestore(intent!.sessionId), queue.confirmCleanupRestore(intent!.sessionId)]);
    expect(outcomes.map((result) => result.status).sort()).toEqual(["executed", "rejected"]);
    expect(api.restoreCleanupTrashItems).toHaveBeenCalledOnce();
  });

  it.each([
    { restored: 0, conflicts: 2, missing: 0 },
    { restored: 0, conflicts: 0, missing: 2 },
    { restored: 1, conflicts: 0, missing: 1 },
  ])("reports conflict and missing counts, never a success toast for %j", async (counts) => {
    api.previewRestoreCleanupTrash.mockResolvedValue(preview([first, second]));
    api.restoreCleanupTrashItems.mockResolvedValue({ ...successResult, ...counts });
    const queue = useOperationQueueStore.getState();
    const intent = await queue.prepareCleanupRestoreIntent([first, second]);
    expect((await queue.confirmCleanupRestore(intent!.sessionId)).status).toBe("executed");
    expect(useOperationQueueStore.getState().lastRestoreSummary).toMatchObject(counts);
    expect(useAppStore.getState().showSuccess).not.toHaveBeenCalled();
    expect(useAppStore.getState().showError).toHaveBeenCalledWith(expect.stringContaining(
      `已恢复 ${counts.restored} · 路径冲突 ${counts.conflicts} · 源文件缺失 ${counts.missing}`
    ));
  });

  it("fails closed when a related batch preview rejects", async () => {
    api.previewRestoreCleanupTrash.mockRejectedValue(new Error("preview offline"));
    const intent = await useOperationQueueStore.getState().prepareCleanupRestoreIntent([first]);
    expect(intent).toBeNull();
    expect(useOperationQueueStore.getState().restoreIntent).toBeNull();
    expect(useOperationQueueStore.getState().cleanupRestoreError).toBeTruthy();
    expect(useOperationQueueStore.getState().restoreTechnicalError).toContain("preview offline");
  });

  it("keeps missing item ids excluded while allowing the verified intersection", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValue(preview([first]));
    const intent = await useOperationQueueStore.getState().prepareCleanupRestoreIntent([first, second]);
    expect(intent?.allowedIds).toEqual(new Set([first.id]));
    expect(intent?.selectedCount).toBe(2);
    expect(intent?.excludedCount).toBe(1);
    expect(intent?.reasonCounts).toEqual({ unavailable: 1 });
  });

  it("re-previews on confirm and creates a new revision when authority changes", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValueOnce(preview([first, second]));
    const intent = await useOperationQueueStore.getState().prepareCleanupRestoreIntent([first, second]);
    expect(intent).not.toBeNull();
    api.previewRestoreCleanupTrash.mockResolvedValueOnce(preview([first, second], false));
    const result = await useOperationQueueStore.getState().confirmCleanupRestore(intent!.sessionId);
    expect(result.status).toBe("stale");
    expect(api.restoreCleanupTrashItems).not.toHaveBeenCalled();
    expect(useOperationQueueStore.getState().restoreIntent?.revision).toBe(2);
  });

  it("deduplicates selected ids, accepts reordered backend preview, and clears used intent after success", async () => {
    api.previewRestoreCleanupTrash.mockResolvedValueOnce(preview([second, first]));
    const intent = await useOperationQueueStore.getState().prepareCleanupRestoreIntent([first, second, first]);
    expect(intent?.selectedIds).toEqual(new Set([first.id, second.id]));
    api.previewRestoreCleanupTrash.mockResolvedValueOnce(preview([first, second]));
    api.restoreCleanupTrashItems.mockResolvedValue(successResult);
    const result = await useOperationQueueStore.getState().confirmCleanupRestore(intent!.sessionId);
    expect(result.status).toBe("executed");
    expect(api.restoreCleanupTrashItems).toHaveBeenCalledWith([first.id, second.id], expect.any(String));
    expect(useOperationQueueStore.getState().restoreIntent).toBeNull();
  });
});
