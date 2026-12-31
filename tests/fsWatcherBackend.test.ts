import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useFsWatcher } from "../src/hooks/useFsWatcher";

const reactMock = vi.hoisted(() => ({
  refs: [] as Array<{ current: unknown }>,
  effects: [] as Array<{ cleanup?: void | (() => void); deps?: unknown[] }>,
  refIndex: 0,
  effectIndex: 0
}));

const apiMocks = vi.hoisted(() => ({
  listScanRoots: vi.fn(),
  onWatcherReconciliationStatus: vi.fn(),
  onFsWatcherError: vi.fn()
}));

vi.mock("react", () => ({
  useRef: (initialValue: unknown) => {
    const index = reactMock.refIndex++;
    reactMock.refs[index] ??= { current: initialValue };
    return reactMock.refs[index];
  },
  useEffect: (effect: () => void | (() => void), deps?: unknown[]) => {
    const index = reactMock.effectIndex++;
    const previous = reactMock.effects[index];
    const changed = !previous || !deps || !previous.deps || deps.some((dep, depIndex) => dep !== previous.deps?.[depIndex]);
    if (!changed) return;
    previous?.cleanup?.();
    reactMock.effects[index] = { deps, cleanup: effect() };
  }
}));

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    listScanRoots: apiMocks.listScanRoots,
    onWatcherReconciliationStatus: apiMocks.onWatcherReconciliationStatus,
    onFsWatcherError: apiMocks.onFsWatcherError
  }
}));

describe("Rust-owned watcher projection", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    reactMock.refs = [];
    reactMock.effects = [];
    reactMock.refIndex = 0;
    reactMock.effectIndex = 0;
    apiMocks.listScanRoots.mockReset().mockResolvedValue([]);
    apiMocks.onWatcherReconciliationStatus.mockReset().mockResolvedValue(() => {});
    apiMocks.onFsWatcherError.mockReset().mockResolvedValue(() => {});
  });

  afterEach(() => {
    reactMock.effects.forEach((entry) => entry.cleanup?.());
    vi.useRealTimers();
  });

  it("subscribes before hydration and coalesces continuous changes without starving a refresh", async () => {
    let finish!: () => void;
    const refresh = vi.fn(async () => {}).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    let subscribe!: () => void;
    apiMocks.onFsWatcherError.mockImplementationOnce(() => new Promise((resolve) => { subscribe = () => resolve(() => {}); }));
    useFsWatcher({ onRefreshData: refresh });
    await vi.advanceTimersByTimeAsync(0);
    expect(apiMocks.listScanRoots).not.toHaveBeenCalled();
    subscribe();
    await vi.advanceTimersByTimeAsync(0);
    expect(apiMocks.listScanRoots).toHaveBeenCalledOnce();
    const handler = apiMocks.onWatcherReconciliationStatus.mock.calls[0][0] as (payload: unknown) => void;
    for (let revision = 1; revision <= 8; revision++) {
      handler({ scanRootId: "busy", rootRevision: revision, healthStatus: "healthy" });
      await vi.advanceTimersByTimeAsync(45);
    }
    expect(refresh).toHaveBeenCalledOnce();
    finish();
    await vi.advanceTimersByTimeAsync(120);
    expect(refresh).toHaveBeenCalledTimes(2);
  });

  it("rolls back partial subscriptions, rehydrates and stops retries on disposal", async () => {
    const unregister = vi.fn();
    const error = vi.fn();
    apiMocks.onWatcherReconciliationStatus.mockResolvedValueOnce(unregister);
    apiMocks.onFsWatcherError.mockRejectedValue(new Error("offline"));
    useFsWatcher({ onRefreshData: vi.fn(), onError: error });
    await vi.advanceTimersByTimeAsync(0);
    expect(unregister).toHaveBeenCalledOnce();
    expect(error).toHaveBeenCalledWith("offline");
    expect(apiMocks.listScanRoots).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(1000);
    expect(apiMocks.onWatcherReconciliationStatus).toHaveBeenCalledTimes(2);
    reactMock.effects.forEach((entry) => entry.cleanup?.());
    await vi.advanceTimersByTimeAsync(5000);
    expect(apiMocks.onWatcherReconciliationStatus).toHaveBeenCalledTimes(2);
  });

  it("does not subscribe from the restricted search window", async () => {
    useFsWatcher({ enabled: false, onRefreshData: vi.fn() });
    await vi.advanceTimersByTimeAsync(0);
    expect(apiMocks.onWatcherReconciliationStatus).not.toHaveBeenCalled();
    expect(apiMocks.listScanRoots).not.toHaveBeenCalled();
  });

  it("rejects old root revisions", async () => {
    const refresh = vi.fn(async () => {});
    useFsWatcher({ enabled: true, onRefreshData: refresh });
    await Promise.resolve();
    await Promise.resolve();

    expect(apiMocks.onWatcherReconciliationStatus).toHaveBeenCalledOnce();

    const handler = apiMocks.onWatcherReconciliationStatus.mock.calls[0][0] as (payload: unknown) => void;
    handler({
      scanRootId: "root-1",
      rootRevision: 4,
      watcherRevision: 2,
      watcherAppliedRevision: 2,
      pending: false,
      needsReconciliation: false,
      healthStatus: "healthy"
    });
    handler({
      scanRootId: "root-1",
      rootRevision: 3,
      watcherRevision: 1,
      watcherAppliedRevision: 1,
      pending: true,
      needsReconciliation: true,
      healthStatus: "reconciliation_required"
    });
    handler({
      scanRootId: "root-1",
      rootRevision: 5,
      watcherRevision: 3,
      watcherAppliedRevision: 2,
      pending: true,
      needsReconciliation: true,
      healthStatus: "reconciliation_required"
    });

    await vi.advanceTimersByTimeAsync(100);
    expect(refresh).toHaveBeenCalledOnce();
  });
});
