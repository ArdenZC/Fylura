import { folderSteps, rootRows } from "../src/views/fileLibrary/compare/FolderSteps";
import { afterEach, expect, it, vi } from "vitest";
import type { BrowseSourceOwner } from "../src/views/fileLibrary/browse/browseSourceOwner";
import { compareFolders } from "../src/views/fileLibrary/compare/compareFolders";
import { prepareSyncCopy, syncCandidates, syncSelection } from "../src/views/fileLibrary/compare/syncPlanModel";
import { useFileManagementStore } from "../src/views/fileLibrary/management/fileManagementStore";
import type { BrowsePresentationEntry } from "../src/views/fileLibrary/presentation/contracts";
import { fileManagementApi } from "../src/api/fileManagementApi";

function file(name: string, session = "a", size = 3): BrowsePresentationEntry {
  return {
    displayName: name, source: "browse", entryKind: "file", materialization: "local", size, modifiedAt: 1,
    renderKey: name as BrowsePresentationEntry["renderKey"],
    entryRef: { kind: "ephemeral", browseSessionId: session, entryId: session + name }
  };
}
const left = [file("new"), file("different"), file("same"), file("type"),
  file("duplicate"), file("duplicate"), file("lossy�"), { ...file("hidden"), isHidden: true }, { ...file("remote"), materialization: "remote_placeholder" as const }];
const right = [file("other", "b"), file("different", "b", 7), file("same", "b"), { ...file("type", "b"), entryKind: "directory" as const }];
const rows = compareFolders(left, right);

it("proposes missing files in the explicit direction, skips unsafe entries and requires opt-in for differences", () => {
  const { candidates, blocked } = syncCandidates(rows, "left");
  expect(blocked).toBe(6);
  expect(syncSelection(candidates, false, new Set())).toEqual({ selected: [{ entry: left[0], changed: false }], bytes: 3n, conflicts: 0 });
  expect(syncSelection(candidates, true, new Set(["anew"]))).toEqual({ selected: [{ entry: left[1], changed: true }], bytes: 3n, conflicts: 1 });
  const reverse = syncCandidates(rows, "right").candidates;
  expect(syncSelection(reverse, false, new Set()).selected.map(x => x.entry)).toEqual([right[0]]);
  expect(syncSelection(reverse, true, new Set()).bytes).toBe(10n);
});

const initial = useFileManagementStore.getState();
afterEach(() => { useFileManagementStore.setState(initial); vi.restoreAllMocks(); });

function setup() {
  const ids = ["a", "b"];
  const sources = ids.map((sessionId, i) => ({
    browse: { sessionId }, sessionId, currentPathRef: { id: sessionId }, enumerationState: "complete",
    collection: { provenance: { enumerationId: sessionId } }, query: { entryKind: "all" }, entries: i ? right : left
  } as unknown as BrowseSourceOwner));
  const surfaces = Object.fromEntries(ids.map((owner, i) => [owner, {
    owner, read: () => ({ visible: true, browseSource: sources[i], routingHint: owner, browse: { sessionId: owner, pathRef: { id: owner } },
      refs: [sources[i].entries[2].entryRef], count: 1, signature: owner, clear: vi.fn(), refresh: vi.fn() })
  }]));
  useFileManagementStore.setState({ surfaces });
  const selected = syncSelection(syncCandidates(rows, "left").candidates, false, new Set()).selected;
  const capture = vi.spyOn(fileManagementApi, "captureTransfer").mockResolvedValue([{ id: "ticket", name: "new", path: "new", isDirectory: false }]);
  const activate = vi.fn();
  return { capture, activate, sources, start: () => prepareSyncCopy(sources, ids, 0, selected, () => true, activate) };
}

it("captures only the proposed Browse refs regardless of pane selection and routes Copy to the other pane", async () => {
  const { capture, activate, start } = setup();
  expect(await start()).toBe(true);
  expect(capture).toHaveBeenCalledWith({ refs: [left[0].entryRef] });
  expect(activate).toHaveBeenCalledWith("b");
  expect(useFileManagementStore.getState().pendingTransfer).toMatchObject({ sourcePaneId: "a", paneId: "b", action: "copy" });
});

it.each([0, 1])("releases tickets if pane %i refreshes during capture", async i => {
  const { capture, activate, sources, start } = setup();
  const pending = start();
  sources[i] = { ...sources[i], enumerationState: "loading" };
  expect(await pending).toBeUndefined();
  expect(capture).toHaveBeenLastCalledWith({ releaseIds: ["ticket"] });
  expect(activate).not.toHaveBeenCalled();
  expect(useFileManagementStore.getState().pendingTransfer).toBeNull();
});

it("does not infer missing destinations from case or Unicode spelling alone", () => {
  const rows = compareFolders([file("Case"), file("é")], [file("case", "b"), file("e\u0301", "b")]);
  expect(syncCandidates(rows, "left")).toEqual({ candidates: [], blocked: 2 });
  expect(syncCandidates(rows, "right")).toEqual({ candidates: [], blocked: 2 });
});

it("rebinds recursive observations only to complete live root rows", () => {
  const entry = file("doc");
  const observed = { ...compareFolders([entry], [])[0], rootObservation: [
    {kind: "file", size: 3, modifiedAt: 1, materialization: "local"}, undefined
  ] };
  expect(rootRows([observed], [entry], [])?.[0].left).toBe(entry);
  expect(rootRows([observed], [{...entry, size: 4}], [])).toBeUndefined();
  expect(rootRows([observed], [entry, file("extra")], [])).toBeUndefined();
  expect(rootRows([observed], [], [])).toBeUndefined();
  expect(rootRows([{...observed, status: "unknown"}], [entry], [])).toBeUndefined();
});

it("refuses ambiguous, hidden and unbound directory steps", () => {
  const dir = {...file("Docs"), entryKind: "directory" as const, pathRef: {id:"bound"} as BrowsePresentationEntry["pathRef"]};
  expect(folderSteps(compareFolders([dir], []))).toHaveLength(1);
  expect(folderSteps(compareFolders([dir, {...dir, displayName:"docs"}], []))).toHaveLength(0);
  expect(folderSteps(compareFolders([{...dir,isHidden:true}], []))).toHaveLength(0);
  expect(folderSteps(compareFolders([{...dir,pathRef:undefined}], []))).toHaveLength(0);
});
