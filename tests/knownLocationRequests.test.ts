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
