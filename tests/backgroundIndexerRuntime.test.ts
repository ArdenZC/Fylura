import { managedStart } from "./managedScanFixture";
import { beforeEach, describe, expect, it, vi } from "vitest";

const runtimeMocks = vi.hoisted(() => ({
  startManagedScan: vi.fn(),
  getManagedScanSnapshot: vi.fn(),
  cancelScanRun: vi.fn(),
  refresh: vi.fn(),
  showError: vi.fn(),
  showToast: vi.fn(),
  isScanning: false
}));

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    startManagedScan: runtimeMocks.startManagedScan,
    getManagedScanSnapshot: runtimeMocks.getManagedScanSnapshot,
    cancelScanRun: runtimeMocks.cancelScanRun
  }
}));

vi.mock("../src/store/useAppStore", () => ({
  useAppStore: { getState: () => ({ searchQuery: "", showError: runtimeMocks.showError, showToast: runtimeMocks.showToast, language: "zh" }) }
}));

vi.mock("../src/store/managedScope", () => ({
  refreshManagedViews: runtimeMocks.refresh
}));

vi.mock("../src/store/useScanManagerStore", () => ({
  useScanManagerStore: { getState: () => ({ isScanning: runtimeMocks.isScanning }) }
}));

import { useBackgroundIndexerStore } from "../src/store/useBackgroundIndexerStore";

describe("background indexer lifecycle", () => {
  beforeEach(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20));
    runtimeMocks.startManagedScan.mockReset();
    runtimeMocks.getManagedScanSnapshot.mockReset().mockResolvedValue(managedStart("completed"));
    runtimeMocks.cancelScanRun.mockReset().mockResolvedValue({});
    runtimeMocks.refresh.mockReset().mockResolvedValue(undefined);
    runtimeMocks.showError.mockReset();
    runtimeMocks.showToast.mockReset();
    runtimeMocks.isScanning = false;
    useBackgroundIndexerStore.setState({
      pendingRoots: [],
      currentRoot: null,
      isBackgroundIndexing: false,
      failedRoots: [],
      completedRoots: []
    });
  });

  it.each([
    "Scan root already has an active run: F:/busy-m1",
    "Scan root overlaps an active root lease: F:/busy-m1 overlaps F:/busy-m1/child (run-1)"
  ])("reports occupied admission as nonfatal without completing or caching the root: %s", async (message) => {
    const root = `F:/busy-m1-${message.includes("overlaps") ? "overlap" : "same"}`;
    runtimeMocks.startManagedScan.mockRejectedValueOnce(new Error(`Validation error: ${message}`));
    useBackgroundIndexerStore.getState().enqueueRoot(root);
    await flushPromises();
    expect(useBackgroundIndexerStore.getState().failedRoots).toEqual([]);
    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual([]);
    expect(useBackgroundIndexerStore.getState().isBackgroundIndexing).toBe(false);
    expect(runtimeMocks.showError).not.toHaveBeenCalled();
    expect(runtimeMocks.showToast).toHaveBeenCalledWith(expect.objectContaining({ type: "info" }));
    expect(runtimeMocks.refresh).not.toHaveBeenCalled();

    runtimeMocks.startManagedScan.mockResolvedValue(managedStart("completed", root));
    useBackgroundIndexerStore.getState().enqueueRoot(root);
    await flushPromises();
    expect(runtimeMocks.startManagedScan).toHaveBeenCalledTimes(2);
    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual([root]);
  });

  it("queues distinct POSIX spellings once each, including the filesystem root", async () => {
    const roots = ["/", "/data/a\\b", "/data/a/b"];
    runtimeMocks.startManagedScan.mockImplementation(({ roots: [root] }) =>
      Promise.resolve(managedStart("completed", root)));
    useBackgroundIndexerStore.getState().enqueueRoots([...roots, "/data/a\\b/"]);
    await vi.waitFor(() => expect(useBackgroundIndexerStore.getState().currentRoot).toBeNull());
    expect(runtimeMocks.startManagedScan.mock.calls.map(([request]) => request.roots[0])).toEqual(roots);
    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual([...roots].reverse());
  });

  it("ignores a stale scan completion after cancellation", async () => {
    const start = deferred<ReturnType<typeof managedStart>>();
    runtimeMocks.startManagedScan.mockReturnValue(start.promise);

    useBackgroundIndexerStore.getState().enqueueRoot("F:/hardening");
    await flushPromises();
    expect(useBackgroundIndexerStore.getState().isBackgroundIndexing).toBe(true);

    const cancelling = useBackgroundIndexerStore.getState().cancelBackgroundIndexing();
    await cancelling;
    expect(useBackgroundIndexerStore.getState().isBackgroundIndexing).toBe(false);

    start.resolve(managedStart("running"));
    await flushPromises();

    expect(runtimeMocks.cancelScanRun).toHaveBeenCalledExactlyOnceWith("background-job-1");
    expect(runtimeMocks.getManagedScanSnapshot).not.toHaveBeenCalled();
    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual([]);
    expect(runtimeMocks.refresh).not.toHaveBeenCalled();
    expect(useBackgroundIndexerStore.getState().currentRoot).toBeNull();
  });

  it("keeps the active job truthful when cancellation RPC fails", async () => {
    runtimeMocks.startManagedScan
      .mockResolvedValueOnce(managedStart("running"))
      .mockResolvedValue(managedStart("completed"));
    runtimeMocks.cancelScanRun.mockRejectedValue(new Error("cancel unavailable"));

    useBackgroundIndexerStore.getState().enqueueRoot("F:/hardening");
    await flushPromises();
    await new Promise((resolve) => setTimeout(resolve, 60));
    await useBackgroundIndexerStore.getState().cancelBackgroundIndexing();

    expect(useBackgroundIndexerStore.getState().isBackgroundIndexing).toBe(true);
    expect(useBackgroundIndexerStore.getState().currentRoot).toBe("F:/hardening");
    expect(runtimeMocks.showError).toHaveBeenCalledWith(expect.stringContaining("cancel"));

    await new Promise((resolve) => setTimeout(resolve, 300));
    await flushPromises();

    expect(runtimeMocks.startManagedScan).toHaveBeenCalledTimes(1);
    expect(runtimeMocks.getManagedScanSnapshot).toHaveBeenCalledExactlyOnceWith("background-session-1");
    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual(["F:/hardening"]);
    expect(runtimeMocks.refresh).toHaveBeenCalledTimes(1);
  });

  // Acceptance: a run that ends with incomplete coverage is a finished job, not a
  // failed one. Pins behaviour rather than the status name — the root must be recorded
  // as indexed and no error surfaced, whatever the backend calls that terminal state.
  it("records the root as indexed when the scan finished with incomplete coverage", async () => {
    // A distinct root: `recentlyIndexedRoots` is module-level state that outlives
    // `beforeEach`, so reusing an earlier test's path would be silently de-duplicated.
    const root = "F:/incomplete-coverage";
    runtimeMocks.startManagedScan.mockResolvedValue(managedStart("requires_reconciliation", root));

    useBackgroundIndexerStore.getState().enqueueRoot(root);
    await flushPromises();
    await new Promise((resolve) => setTimeout(resolve, 60));
    await flushPromises();

    expect(useBackgroundIndexerStore.getState().completedRoots).toEqual([root]);
    expect(useBackgroundIndexerStore.getState().failedRoots).toEqual([]);
    expect(runtimeMocks.showError).not.toHaveBeenCalled();
    expect(runtimeMocks.refresh).toHaveBeenCalledTimes(1);
  });
});

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

async function flushPromises() {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}
