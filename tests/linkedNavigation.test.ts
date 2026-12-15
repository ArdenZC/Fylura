import { describe, expect, it, vi } from "vitest";
import { advanceLink } from "../src/views/fileLibrary/workbench/LinkedNavigation";
import type { BrowseSourceOwner } from "../src/views/fileLibrary/browse/browseSourceOwner";

function folder(sessionId: string, nested = false) {
  const root = { id: sessionId + "-root" };
  const child = { id: sessionId + "-child" };
  const crumbs = [root, child].map(pathRef => ({ sessionId, pathRef, label: "Design" }));
  return {
    sessionId, browse: { sessionId }, currentPathRef: nested ? child : root,
    breadcrumbs: crumbs.slice(0, nested ? 2 : 1), enumerationState: "complete",
    queryText: "", queryEntryKind: "all",
    entries: [{ displayName: "Design", entryKind: "directory", pathRef: child,
      entryRef: { browseSessionId: sessionId } }],
    navigateInto: vi.fn(() => true), navigateToBreadcrumb: vi.fn(() => true),
  } as unknown as BrowseSourceOwner;
}

function fixture() {
  const left = folder("a");
  const right = folder("b");
  const pair = { ids: ["1","2"], previous: [left,right], levels: [["a-root","b-root"]] };
  return { left, right, pair };
}

describe("relative pane navigation", () => {
  it("uses peer refs, suppresses echoes and follows ancestors in reverse", () => {
    const { pair, right } = fixture();
    const a = folder("a", true);
    const b = folder("b", true);
    expect(advanceLink(pair, [a, right])).toBe(true);
    expect(right.navigateInto).toHaveBeenCalledWith(right.entries[0]);
    expect(advanceLink(pair, [a, right])).toBe(true);
    expect(right.navigateInto).toHaveBeenCalledTimes(1);
    expect(advanceLink(pair, [a, b])).toBe(true);
    expect(a.navigateInto).not.toHaveBeenCalled();
    expect(advanceLink(pair, [a, right])).toBe(true);
    expect(a.navigateToBreadcrumb).toHaveBeenCalledWith(a.breadcrumbs[0]);
  });
  it.each(["missing", "duplicate", "partial", "stale", "failed", "loop", "file"])("stops on %s", reason => {
    const { pair, right } = fixture();
    const entry = right.entries[0];
    if (reason === "missing") Object.assign(right, { entries: [] });
    if (reason === "duplicate") Object.assign(right, { entries: [entry, entry] });
    if (reason === "partial") Object.assign(right, { enumerationState: "partial" });
    if (reason === "stale") Object.assign(entry.entryRef, { browseSessionId: "old" });
    if (reason === "failed") Object.assign(right, { enumerationError: true });
    if (reason === "loop") Object.assign(entry, { pathRef: right.currentPathRef });
    if (reason === "file") Object.assign(entry, { entryKind: "file" });
    expect(advanceLink(pair, [folder("a", true), right])).toBe(false);
    expect(right.navigateInto).not.toHaveBeenCalled();
  });
});
