// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { useOperationQueueStore } from "../src/store/useOperationQueueStore";
import { useWorkbenchMutations } from "../src/views/fileLibrary/workbench/useWorkbenchMutations";
import type { FileWorkbenchModel } from "../src/views/fileLibrary/workbench/workbenchModel";

const host = vi.hoisted(() => ({ platform: "darwin" }));
vi.mock("../src/contexts/AppContexts", () => ({ useChromeContext: () => host }));

afterEach(() => {
  useOperationQueueStore.setState({ cleanupRestoreResult: null });
  vi.unstubAllGlobals();
});

it.each([
  ["darwin", "/data/a\\b/doc\\name", "/data/a\\b", "/data/a/b/doc"],
  ["darwin", "/data/a\\b/doc", "/data/a\\b", "/data/a/b"],
  ["win32", "\\\\?\\UNC\\host\\share\\a\\doc", "//host/share/a", "//host/share/b"],
  ["win32", "C:\\doc", "C:/", "C:/nested"]
])("refreshes the actual parent after Restore on %s for %s", async (platform, originalPath, parent, other) => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  host.platform = platform;
  const panes = [parent, other].map((path, index) => ({
    id: String(index), path, controller: { getState: () => ({ mode: "browse" }) }
  }));
  const model = { getSnapshot: () => ({ tabs: [{ panes }] }) } as unknown as FileWorkbenchModel;
  let epochs: Record<string, number> = {};
  function Probe() {
    epochs = useWorkbenchMutations(model).mutationEpochs;
    return null;
  }
  const root = createRoot(document.createElement("div"));
  try {
    await act(async () => root.render(<Probe />));
    await act(async () => {
      useOperationQueueStore.setState({
        cleanupRestoreResult: {
          restored: 1, conflicts: 0, missing: 0, failed: 0, canceled: 0,
          logs: [{ itemId: "a", originalPath, trashPath: "/trash/doc", status: "restored", message: "" }]
        }
      });
    });
    expect(epochs).toEqual({ "0": 1 });
  } finally {
    await act(async () => root.unmount());
  }
});
