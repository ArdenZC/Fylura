import { afterEach, describe, expect, it, vi } from "vitest";
import { tauriApi, type ManagedScanStartDto, type ScanRunDto } from "../src/api/tauriApi";
import { useScanManagerStore } from "../src/store/useScanManagerStore";

function snapshot(id: string, revision = 1, status = "running"): ManagedScanStartDto {
  const base = {
    status, phase: status, revision, cancelRequested: false, scannedFiles: revision,
    scannedDirectories: 0, warningsCount: 0, errorsCount: 0, startedAt: 1,
    finishedAt: null, lastCheckpointAt: 1, errorCode: null, errorMessage: null,
    resultJson: null, createdAt: 1, updatedAt: revision
  };
  const run: ScanRunDto = {
    ...base, id: id + "-run", parentSessionId: id, generation: 1, rootPath: "F:/fixture",
    scanRootId: "root", processedBytes: 0, metadataErrorCount: 0, coverageErrorCount: 0,
    coverageComplete: false, staleReconciliationAllowed: false, sessionRevision: revision,
    watcherRevisionAtStart: 0
  };
  return {
    session: {
      ...base, id, requestKey: null, canonicalRequestHash: null, requestedRootCount: 1,
      effectiveRootCount: 1, completedRootCount: 0, failedRootCount: 0, cancelledRootCount: 0,
      coveredRootCount: 0, unstartedRootCount: 0, dedupeRequested: false,
      dedupeDispatchState: "not_requested", dedupeAttemptCount: 0, dedupeJobId: null,
      dedupeLastError: null, roots: []
    },
    runs: [run]
  };
}

function deferred() {
  let resolve!: (value: ManagedScanStartDto) => void;
  const promise = new Promise<ManagedScanStartDto>((done) => { resolve = done; });
  return { promise, resolve };
}

describe("managed scan snapshot ordering", () => {
  afterEach(() => {
    useScanManagerStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("keeps a completed session despite late snapshots and older run generations", async () => {
    const store = useScanManagerStore.getState();
    const initial = snapshot("a", 2);
    vi.spyOn(tauriApi, "listScanRuns").mockResolvedValue(initial.runs);
    const pending = deferred();
    const api = vi.spyOn(tauriApi, "getManagedScanSnapshot")
      .mockResolvedValueOnce(initial)
      .mockReturnValueOnce(pending.promise)
      .mockResolvedValueOnce(snapshot("a", 4, "completed"));
    await store.refreshManagedScanState();
    const old = store.refreshManagedScanState();
    await store.refreshManagedScanState();
    pending.resolve(snapshot("a", 3));
    await old;
    const stale = snapshot("a", 5, "completed");
    stale.runs[0].generation = 0;
    api.mockResolvedValueOnce(stale);
    await store.refreshManagedScanState();
    const current = useScanManagerStore.getState();
    expect(current.lastSessionRevision).toBe(4);
    expect(current.lastRunRevision).toBe(4);
    expect(current.scanState.status).toBe("completed");
    expect(current.activeScanRunId).toBeNull();
  });

  it("ignores an old admission and finally after reset while a successor is admitting", async () => {
    const store = useScanManagerStore.getState();
    vi.spyOn(store, "initializeScanListeners").mockResolvedValue(undefined);
    const first = deferred();
    const second = deferred();
    const start = vi.spyOn(tauriApi, "startManagedScan")
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    const previous = store.scanPath("F:/first");
    await Promise.resolve();
    store.reset();
    const current = store.scanPath("F:/second");
    await Promise.resolve();
    first.resolve(snapshot("old", 9, "completed"));
    await previous;
    await store.refreshManagedScanState();
    expect(useScanManagerStore.getState().isScanning).toBe(true);
    expect(useScanManagerStore.getState().activeScanSessionId).toBeNull();
    second.resolve(snapshot("new", 2, "completed"));
    await current;
    expect(start).toHaveBeenCalledTimes(2);
    expect(useScanManagerStore.getState().activeScanSessionId).toBe("new");
    expect(useScanManagerStore.getState().isScanning).toBe(false);
  });
});
