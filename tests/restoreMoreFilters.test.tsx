// @vitest-environment happy-dom

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ChromeProvider, type ChromeContextValue } from "../src/contexts/AppContexts";
import { makeTranslator } from "../src/i18n";
import { useOperationQueueStore } from "../src/store/useOperationQueueStore";
import type { OperationLog } from "../src/types/domain";
import { RestoreView } from "../src/views/restore/RestoreView";

const apiMocks = vi.hoisted(() => ({
  getOperationLogs: vi.fn(),
  listCleanupTrashBatches: vi.fn(),
  previewRestoreCleanupTrash: vi.fn()
}));

vi.mock("../src/api/tauriApi", () => ({ tauriApi: apiMocks }));

const t = makeTranslator("zh");
const chrome = {
  t,
  language: "zh",
  setView: vi.fn()
} as unknown as ChromeContextValue;

function log(id: string, overrides: Partial<OperationLog> = {}): OperationLog {
  return {
    id,
    batch_id: "batch-1",
    operation_type: "move",
    source_path: `C:/before/${id}`,
    target_path: `C:/after/${id}`,
    old_name: `${id}.txt`,
    new_name: `${id}.txt`,
    status: "success",
    error_message: null,
    created_at: "1710000000000",
    can_undo: true,
    path_before: `C:/before/${id}`,
    path_after: `C:/after/${id}`,
    name_before: `${id}.txt`,
    name_after: `${id}.txt`,
    can_restore: true,
    restored_at: null,
    restore_status: "not_restored",
    restore_error: null,
    ...overrides
  };
}

let root: Root;
let container: HTMLDivElement;

async function flush(count = 4) {
  for (let index = 0; index < count; index += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }
}

async function flushFrame() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

function cleanupBatch(id: string, names: string[]) {
  const createdAt = "1710000000000";
  return {
    id, createdAt,
    items: names.map((name) => ({
      id: `${id}-${name}`, batchId: id, name, originalPath: `/${name}`, trashPath: `/trash/${name}`,
      status: "moved", size: 7, movedAt: createdAt, restoredAt: null, message: null
    }))
  };
}

function preview(batch: ReturnType<typeof cleanupBatch>, canRestore = true) {
  return {
    batchId: batch.id,
    items: batch.items.map((item) => ({
      ...item, canRestore: canRestore && item.status === "moved", blockingReason: canRestore ? null : "conflict"
    }))
  };
}

async function refreshTrash() {
  await act(async () => { window.dispatchEvent(new CustomEvent("zc:trash-refresh")); });
  await flush();
}

describe("Restore More filters", () => {
  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.clearAllMocks();
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
      callback(0);
      return 0;
    });
    apiMocks.getOperationLogs.mockResolvedValue([]);
    apiMocks.listCleanupTrashBatches.mockResolvedValue([]);
    apiMocks.previewRestoreCleanupTrash.mockReset();
    useOperationQueueStore.setState({
      operationLogs: [],
      requestedCleanupBatchId: null,
      selectedOperationIds: new Set(),
      restoreIntent: null,
      restoreError: "",
      cleanupRestoreError: "",
      restoreTechnicalError: "",
      operationProgress: null,
      activeOperationKind: null,
      cleanupRestoreProgress: null,
      cleanupRestoreResult: null,
      listenersRegistered: false,
      registrationPromise: null
    });
    document.body.innerHTML = '<div id="test-root"></div>';
    container = document.getElementById("test-root") as HTMLDivElement;
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    vi.restoreAllMocks();
    document.body.innerHTML = "";
  });

  it("requires an affirmative Safe Trash preview and refreshes both sources without counting restored items", async () => {
    const batch = cleanupBatch("trash", ["cache", "done"]);
    batch.items[1].status = "restored";
    const counts = vi.fn((event: Event) => (event as CustomEvent<number>).detail);
    window.addEventListener("zc:cleanup-trash-count", counts);
    try {
      apiMocks.listCleanupTrashBatches.mockResolvedValue([batch]);
      apiMocks.getOperationLogs.mockResolvedValue([
        log("system", { operation_type: "move_to_trash", path_after: "Recycle Bin" }),
        log("done", { operation_type: "move_to_trash", restore_status: "restored" })
      ]);
      await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: <RestoreView safeTrashOnly /> })));
      await flush();
      expect(counts).toHaveReturnedWith(1);
      expect(container.querySelectorAll(".zc-trash-table-row")).toHaveLength(1);
      const action = () => container.querySelector<HTMLButtonElement>(".zc-trash-restore-btn")!;
      const checkbox = () => container.querySelector<HTMLInputElement>('.zc-trash-table-row input[type="checkbox"]')!;
      expect(apiMocks.previewRestoreCleanupTrash).not.toHaveBeenCalled();
      expect(action().textContent).toBe(t("cleanupPreviewCheck"));
      expect(action().getAttribute("aria-description")).toBe(t("cleanupPreviewPending"));
      expect(checkbox().disabled).toBe(true);
      apiMocks.previewRestoreCleanupTrash.mockResolvedValue(preview(batch, false));
      await act(async () => action().click());
      expect(action().textContent).toBe(t("safeTrashRestoreItem"));
      expect(action().disabled).toBe(true);
      expect(container.textContent).toContain(t("historyCleanupConflict"));
      apiMocks.previewRestoreCleanupTrash.mockResolvedValue(preview(batch));
      await refreshTrash();
      expect(apiMocks.previewRestoreCleanupTrash).toHaveBeenCalledTimes(1);
      expect(checkbox().disabled).toBe(true);
      await act(async () => action().click());
      expect(action().textContent).toBe(t("safeTrashRestoreItem"));
      expect(action().disabled).toBe(false);
      await act(async () => checkbox().click());
      expect(container.querySelector("[data-history-selection-bar]")).not.toBeNull();
      await refreshTrash();
      expect(checkbox().disabled).toBe(true);
      expect(container.querySelector("[data-history-selection-bar]")).toBeNull();
      expect(apiMocks.previewRestoreCleanupTrash).toHaveBeenCalledTimes(2);
      expect(apiMocks.getOperationLogs).toHaveBeenCalledTimes(3);
      expect(apiMocks.listCleanupTrashBatches).toHaveBeenCalledTimes(3);
    } finally {
      window.removeEventListener("zc:cleanup-trash-count", counts);
    }
  });

  it("only checks the requested batch, deduplicates in-flight requests and drops late results on refresh", async () => {
    const first = cleanupBatch("first", ["one", "two"]);
    const second = cleanupBatch("second", ["other"]);
    let finish!: (result: ReturnType<typeof preview>) => void;
    apiMocks.listCleanupTrashBatches.mockResolvedValue([first, second]);
    apiMocks.previewRestoreCleanupTrash.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await act(async () => root.render(<ChromeProvider value={chrome}><RestoreView safeTrashOnly /></ChromeProvider>));
    await flush();
    const actions = () => [...container.querySelectorAll<HTMLButtonElement>(".zc-trash-restore-btn")];
    expect(apiMocks.previewRestoreCleanupTrash).not.toHaveBeenCalled();
    await act(async () => { actions()[0].click(); actions()[1].click(); });
    expect(apiMocks.previewRestoreCleanupTrash.mock.calls).toEqual([[first.id]]);
    expect(actions().map((action) => action.disabled)).toEqual([true, true, false]);
    expect(actions()[0].getAttribute("aria-description")).toBe(t("cleanupPreviewLoading"));
    await refreshTrash();
    apiMocks.previewRestoreCleanupTrash.mockResolvedValueOnce(preview(first, false));
    await act(async () => actions()[1].click());
    await act(async () => finish(preview(first)));
    expect(actions().map((action) => action.disabled)).toEqual([true, true, false]);
    expect(actions()[0].getAttribute("aria-description")).toBe(t("historyCleanupConflict"));
    expect(actions()[2].getAttribute("aria-description")).toBe(t("cleanupPreviewPending"));
    expect(apiMocks.previewRestoreCleanupTrash.mock.calls).toEqual([[first.id], [first.id]]);
  });

  it("opens cleanup history without verifying and retries a failed batch without preloading its neighbors", async () => {
    const first = cleanupBatch("first", ["one"]);
    const second = cleanupBatch("second", ["other"]);
    apiMocks.listCleanupTrashBatches.mockResolvedValue([first, second]);
    apiMocks.previewRestoreCleanupTrash.mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(preview(second))
      .mockResolvedValueOnce(preview(first));
    useOperationQueueStore.setState({ requestedCleanupBatchId: first.id });
    await act(async () => root.render(<ChromeProvider value={chrome}><RestoreView /></ChromeProvider>));
    await flush();
    const inspector = () => container.querySelector('[data-cleanup-batch-id="first"]')!;
    const verify = (text: string) => [...inspector().querySelectorAll("button")].find((button) => button.textContent === text)!;
    expect(inspector().textContent).toContain(t("cleanupPreviewPending"));
    expect(apiMocks.previewRestoreCleanupTrash).not.toHaveBeenCalled();
    await act(async () => verify(t("cleanupPreviewBatch")).click());
    expect(inspector().textContent).toContain(t("cleanupPreviewFailed"));
    await act(async () => verify(t("cleanupPreviewRetry")).click());
    expect(inspector().querySelector<HTMLInputElement>("input")?.disabled).toBe(true);
    await act(async () => verify(t("cleanupPreviewRetry")).click());
    expect(inspector().querySelector<HTMLInputElement>("input")?.disabled).toBe(false);
    expect(container.querySelector('[data-cleanup-history-batch-id="first"]')?.textContent).toContain(`1 ${t("restorable")}`);
    expect(container.querySelector('[data-cleanup-history-batch-id="second"]')?.textContent).toContain(t("cleanupPreviewPending"));
    expect(apiMocks.listCleanupTrashBatches).toHaveBeenCalledOnce();
    expect(apiMocks.previewRestoreCleanupTrash.mock.calls).toEqual([[first.id], [first.id], [first.id]]);
  });

  it("closes More filters, updates the filter, and restores focus to the trigger", async () => {
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(RestoreView) })));
    await flush();

    const trigger = container.querySelector<HTMLButtonElement>('[aria-controls="history-more-filters"]')!;
    await act(async () => trigger.click());
    await flushFrame();

    const dialog = container.querySelector<HTMLElement>('[role="dialog"][aria-label="更多筛选"]')!;
    const firstFilter = dialog.querySelector<HTMLButtonElement>("button")!;
    expect(document.activeElement).toBe(firstFilter);

    await act(async () => firstFilter.click());
    await flush();

    expect(container.querySelector('[role="dialog"][aria-label="更多筛选"]')).toBeNull();
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(trigger);

    await act(async () => trigger.click());
    await flushFrame();
    expect(container.querySelector<HTMLElement>('[role="dialog"][aria-label="更多筛选"]')?.querySelector<HTMLButtonElement>("button")?.getAttribute("aria-pressed")).toBe("true");
  });

  it("keeps Escape focus restoration for the More filters dialog", async () => {
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(RestoreView) })));
    await flush();

    const trigger = container.querySelector<HTMLButtonElement>('[aria-controls="history-more-filters"]')!;
    await act(async () => trigger.click());
    await flush();
    expect(container.querySelector('[role="dialog"][aria-label="更多筛选"]')).not.toBeNull();

    await act(async () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    await flush();

    expect(container.querySelector('[role="dialog"][aria-label="更多筛选"]')).toBeNull();
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(trigger);
  });

  it("drops a selected history item when refresh makes it non-restorable", async () => {
    const current = log("refresh-me");
    apiMocks.getOperationLogs.mockResolvedValue([current]);
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(RestoreView) })));
    await flush();

    const batchRow = container.querySelector<HTMLElement>('[role="option"]');
    expect(batchRow).not.toBeNull();
    await act(async () => batchRow?.click());
    await flush();
    const itemCheckbox = container.querySelector<HTMLInputElement>('input[type="checkbox"][aria-label^="选择此操作"]');
    expect(itemCheckbox).not.toBeNull();
    await act(async () => itemCheckbox?.click());
    await flush();
    expect(container.querySelector("[data-history-selection-bar]")).not.toBeNull();

    act(() => useOperationQueueStore.setState({ operationLogs: [log("refresh-me", { can_restore: false })] }));
    await flush();

    expect(container.querySelector("[data-history-selection-bar]")).toBeNull();
    expect(container.querySelector<HTMLInputElement>('input[type="checkbox"][aria-label^="选择此操作"]')?.disabled).toBe(true);
  });

});
