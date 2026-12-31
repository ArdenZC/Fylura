import { describe, expect, it, vi, afterEach } from "vitest";
import { fileWorkspaceApi as api } from "../src/api/fileWorkspaceApi";
import { compareTree, inspectRows } from "../src/views/fileLibrary/compare/deepComparison";
import { compareInTurns, type ComparisonRow } from "../src/views/fileLibrary/compare/compareFolders";
import type { BrowseSourceOwner } from "../src/views/fileLibrary/browse/browseSourceOwner";
import type { BrowsePresentationEntry } from "../src/views/fileLibrary/presentation/contracts";

const file = (name: string) => ({
  displayName: name, entryKind: "file", size: 8, modifiedAt: 10, materialization: "local",
  entryRef: { kind: "ephemeral", browseSessionId: "pane", entryId: name }
} as BrowsePresentationEntry);
afterEach(() => vi.restoreAllMocks());
describe("comparison boundaries", () => {
  it.each([1000, 10000, 100000])("keeps the last page and exact pairs at %i per side", async count => {
    const entries = Array.from({ length: count }, (_, i) => file("f" + i));
    const before = performance.now();
    const rows = await compareInTurns(new AbortController().signal, entries, [...entries].reverse());
    console.info({ count, completeMs: performance.now() - before, processPeakKiB: process.resourceUsage().maxRSS });
    expect(rows).toHaveLength(count);
    expect(rows.at(-1)?.right).toBe(entries.at(-1));
  }, 30000);
  it("stops grouping on abort before publishing partial results", async () => {
    const controller = new AbortController();
    const pending = compareInTurns(controller.signal, Array(10000).fill(file("f")), []);
    controller.abort();
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
  });
  it("hashes identical metadata, refuses unavailable pairs and detects type conflicts", async () => {
    const check = vi.spyOn(api, "compareContent").mockResolvedValue("different");
    const rows: ComparisonRow[] = ["a","b","c"].map(name => ({ name, key:name, status:"same", left:file(name), right:file(name) }));
    rows[1].right = { ...file("b"), materialization:"remote_placeholder" };
    rows[2].right = { ...file("c"), entryKind:"directory" };
    await inspectRows(rows, true, new AbortController().signal, vi.fn());
    expect(check).toHaveBeenCalledTimes(1);
    expect(rows.map(row => row.status)).toEqual(["different","unknown","conflict"]);
  });
  it("keeps spelling conflicts blocked and skips unnecessary content reads", async () => {
    const check = vi.spyOn(api, "compareContent").mockResolvedValue("same");
    const signal = new AbortController().signal;
    const rows = await compareInTurns(signal, [file("A"), file("a"), file("other")],
      [file("a"), { ...file("other"), size: 42 }]);
    await inspectRows(rows, true, signal, vi.fn());
    expect(rows.map(row => row.status)).toEqual(["conflict", "conflict", "different"]);
    expect(check).not.toHaveBeenCalled();
  });
  it("keeps a denied subtree unknown and disposes both private sessions", async () => {
    const sources = ["left","right"].map(id => ({ currentPathRef:{id}, browse:{rootPathRef:{id},location:{ref:{kind:"managed",scanRootId:id}}} } as unknown as BrowseSourceOwner));
    let index = 0;
    vi.spyOn(api,"locationBrowse").mockImplementation(async () => ({...sources[index].browse!,sessionId:"new"+index++}));
    const dispose = vi.spyOn(api,"browseDispose").mockResolvedValue();
    vi.spyOn(api,"browseRetainPath").mockResolvedValue();
    vi.spyOn(api,"browseReleasePath").mockResolvedValue();
    vi.spyOn(api,"browseStartEnumeration").mockImplementation(async ({pathRef,sessionId,requestId}) => {
      const child = pathRef.id === "sub";
      if (child && sessionId === "new1") throw Error("denied");
      return { sessionId, requestId, enumerationId:"e",completion:"complete",entries:[{
        ref:{kind:"ephemeral",browseSessionId:sessionId,entryId:"e"},displayPath:"unused",materialization:"local",
        name: child ? "data" : "sub",kind: child ? "file" : "directory",pathRef:{id:"sub"}
      }] };
    });
    const result = await compareTree(sources,true,false,new AbortController().signal,vi.fn());
    expect(result.partial).toBe(true);
    expect(result.rows.at(-1)).toMatchObject({name:"sub/data",status:"unknown"});
    expect(dispose.mock.calls).toEqual([[{sessionId:"new0"}],[{sessionId:"new1"}]]);
  });
});

it("publishes only inspected rows and cancels the outstanding pair before a third read", async () => {
  const controller = new AbortController();
  const first = vi.fn();
  const rows: ComparisonRow[] = ["a", "b", "c"].map(name => ({
    name, key: name, status: "same", left: file(name), right: file(name)
  }));
  const check = vi.spyOn(api, "compareContent").mockResolvedValueOnce("different")
    .mockImplementationOnce((_left, _right, signal) => new Promise(resolve => {
      expect(signal).toBe(controller.signal);
      signal!.addEventListener("abort", () => resolve("unknown"), { once: true });
    }));
  const work = inspectRows(rows, true, controller.signal, vi.fn(), first);
  await vi.waitFor(() => expect(check).toHaveBeenCalledTimes(2));
  expect(first).toHaveBeenCalledWith([expect.objectContaining({ name: "a", status: "different" })]);
  controller.abort();
  await expect(work).rejects.toMatchObject({ name: "AbortError" });
  expect(check).toHaveBeenCalledTimes(2);
  expect(first).toHaveBeenCalledTimes(1);
});

it("preserves duplicate indices and missing sides in compact grouping", async () => {
  const { pairNames } = await import("../src/views/fileLibrary/compare/compareFolders");
  expect([...pairNames(["a","b","a","c","c"], ["b","a","b","d","d"])]).toEqual([
    [0,-1,true], [2,-1,true], [-1,1,true],
    [1,-1,true], [-1,0,true], [-1,2,true],
    [3,-1,true], [4,-1,true], [-1,3,true], [-1,4,true]
  ]);
});
