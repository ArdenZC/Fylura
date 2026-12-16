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

describe("linked navigation lifetime", () => {
  it("follows back then forward using fresh entries, even when switching sides", () => {
    const {pair, left, right} = fixture();
    const a = folder("a", true);
    const b = folder("b", true);
    expect(advanceLink(pair, [a,right])).toBe(true);
    expect(advanceLink(pair, [a,b])).toBe(true);
    expect(advanceLink(pair, [left,b])).toBe(true);
    expect(advanceLink(pair, [left,right])).toBe(true);
    expect(advanceLink(pair, [left,b])).toBe(true);
    expect(left.navigateInto).toHaveBeenCalledWith(left.entries[0]);
  });

  it("never echoes a stale navigation when both sides change", () => {
    const {pair,left,right} = fixture();
    expect(advanceLink(pair, [folder("a",true),folder("b",true)])).toBe(false);
    expect(left.navigateInto).not.toHaveBeenCalled();
    expect(right.navigateInto).not.toHaveBeenCalled();
  });

  it.each(["closed","restored","renamed","offline","ambiguity","changed"])("detaches on %s", reason => {
    const {pair,right} = fixture();
    const peer = folder("b");
    if (reason === "renamed") Object.assign(peer.breadcrumbs[0], {label:"Other"});
    if (reason === "offline") Object.assign(peer,{changeState:"failed"});
    if (reason === "ambiguity") Object.assign(peer,{breadcrumbs:[...peer.breadcrumbs,...peer.breadcrumbs]});
    if (reason === "changed") Object.assign(peer,{pendingChange:{}});
    const source = folder("a",true);
    expect(advanceLink(pair, reason === "closed" ? [source] : [source, reason === "restored" ? folder("c") : peer])).toBe(false);
    expect(peer.navigateInto).not.toHaveBeenCalled();
    expect(right.navigateInto).not.toHaveBeenCalled();
  });
});
