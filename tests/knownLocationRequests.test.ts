import { beforeEach, describe, expect, it, vi } from "vitest";
import { invokeCommand } from "../src/api/core";
import { fileManagementApi } from "../src/api/fileManagementApi";

vi.mock("../src/api/core", () => ({ invokeCommand: vi.fn() }));

describe("file library known locations", () => {
  const read = fileManagementApi.fileLibraryKnownLocations;
  const invoke = vi.mocked(invokeCommand);
  beforeEach(() => { invoke.mockReset(); });

  it("shares concurrent reads and refreshes after completion", async () => {
    invoke.mockResolvedValue([]);
    const first = read();
    expect(read()).toBe(first);
    expect(invoke).toHaveBeenCalledExactlyOnceWith("file_workspace_known_locations");
    await first;
    await read();
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("allows a fresh read after a failed request", async () => {
    invoke.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce([]);
    await expect(read()).rejects.toThrow("offline");
    await expect(read()).resolves.toEqual([]);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
});

describe("saved places", () => {
  const places = fileManagementApi.fileLibraryPlaces;
  const invoke = vi.mocked(invokeCommand);
  beforeEach(() => { invoke.mockReset(); });

  it("shares only pending empty reads and retries after failure", async () => {
    invoke.mockRejectedValueOnce(new Error("offline")).mockResolvedValue([]);
    const first = places();
    expect(places({})).toBe(first);
    await expect(first).rejects.toThrow("offline");
    await places();
    await places();
    expect(invoke).toHaveBeenCalledTimes(3);
  });

  it("never shares visits or edits with a pending read", async () => {
    invoke.mockResolvedValue([]);
    const visit = { sessionId: "s", pathRef: { id: "p" } };
    const remove = { removeId: "a" };
    await Promise.all([places(), places(visit), places(), places(remove), places()]);
    expect(invoke.mock.calls.map(([, args]) => args)).toEqual(
      [{}, visit, {}, remove, {}].map(request => ({ request }))
    );
  });

  it("does not clear a newer pending read when an older one finishes", async () => {
    let finishStale!: () => void;
    let finishFresh!: () => void;
    invoke.mockImplementationOnce(() => new Promise(resolve => { finishStale = () => resolve([]); }))
      .mockResolvedValueOnce([])
      .mockImplementationOnce(() => new Promise(resolve => { finishFresh = () => resolve([]); }));
    const stale = places();
    await places({ removeId: "a" });
    const fresh = places();
    finishStale();
    await stale;
    expect(places()).toBe(fresh);
    finishFresh();
    await fresh;
    expect(invoke).toHaveBeenCalledTimes(3);
  });
});
