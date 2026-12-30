// @vitest-environment happy-dom

import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import { fileWorkspaceApi } from "../src/api/fileWorkspaceApi";
import { FileWorkspaceController } from "../src/fileWorkspace";
import { makeTranslator } from "../src/i18n";
import type { BrowseEntry, BrowsePage } from "../src/types/fileWorkspace";
import { FileLibraryExperienceController } from "../src/views/fileLibrary/fileLibraryExperience";
import { projectBrowseSelection } from "../src/views/fileLibrary/browse/browseEntrySnapshot";
import {
  createBrowsePageMerger, useBrowseSourceOwner, type BrowseSourceOwner
} from "../src/views/fileLibrary/browse/browseSourceOwner";

const sessionId = "pane-a";
function entry(id: number, browseSessionId = sessionId): BrowseEntry {
  const name = "item-" + String(id).padStart(6, "0");
  return {
    ref: { kind: "ephemeral", browseSessionId, entryId: String(id) },
    name, displayPath: name, kind: "file", materialization: "local"
  };
}

describe("Browse snapshots", () => {
  it("isolates append-only lookups by pane, session and snapshot length", () => {
    const merge = createBrowsePageMerger();
    const first = merge([entry(1)]);
    const next = merge([entry(1), entry(2), entry(2), entry(1, "other")]);
    expect(Array.isArray(next.entries)).toBe(true);
    expect(first.entries).toEqual([next.entries[0]]);
    expect(first.indexOf(sessionId, "2")).toBe(-1);
    expect(first.indexOf("other", "1")).toBe(-1);
    expect(next.indexOf(sessionId, "1")).toBe(0);
    expect(next.indexOf(sessionId, "2")).toBe(1);
    expect(next.indexOf("other", "1")).toBe(2);
    expect(merge([entry(1)]).entries).toBe(next.entries);
    expect(createBrowsePageMerger()([entry(2)]).indexOf(sessionId, "2")).toBe(0);
  });

  it("does not bind unpublished IDs to a later row after a malformed page fails", () => {
    const merge = createBrowsePageMerger();
    const first = merge([entry(1)]);
    const malformed = JSON.parse("{}") as BrowseEntry;
    expect(() => merge([entry(2), malformed])).toThrow();
    const retry = merge([entry(3)]);
    expect(retry.indexOf(sessionId, "2")).toBe(-1);
    expect(retry.indexOf(sessionId, "3")).toBe(1);
    expect(retry.entries[0]).toBe(first.entries[0]);
    expect(merge([entry(2)]).indexOf(sessionId, "2")).toBe(2);
  });

  it("projects sparse, dense and directory selections in listing order", () => {
    const rows = Array.from({ length: 50 }, (_, i) => entry(i));
    rows[1].isHidden = true;
    const snapshot = createBrowsePageMerger()([...rows, entry(1, "other")]);
    const indexOf = vi.fn(snapshot.indexOf);
    const sparse = new Set(["49", "1", "missing", "2"]);
    const selection = projectBrowseSelection({ ...snapshot, indexOf }, sessionId, sparse, null);
    expect(indexOf).toHaveBeenCalledTimes(sparse.size);
    expect(selection.refs).toEqual([rows[1].ref, rows[2].ref, rows[49].ref]);
    const all = new Set(rows.map(row => row.ref.entryId).reverse());
    expect(projectBrowseSelection(snapshot, sessionId, all, null).refs).toEqual(rows.map(row => row.ref));
    const directory = projectBrowseSelection(snapshot, sessionId, new Set(), {
      sessionId, includeHidden: false, excludedEntryIds: new Set(["0"])
    });
    expect(directory.refs).toEqual(rows.slice(2).map(row => row.ref));
    expect([...directory.ids]).toEqual(rows.slice(2).map(row => row.ref.entryId));
  });

  it("keeps initial reads small and bounds publication work for 100k sorted, filtered rows", async () => {
    const sizes: number[] = [];
    const count = 100_000;
    const page = (offset: number, size: number): BrowsePage => {
      sizes.push(size);
      const end = Math.min(offset + size, count);
      return {
        sessionId, requestId: "list", enumerationId: "sorted",
        entries: Array.from({ length: end - offset }, (_, i) => entry(i + offset)),
        ...(end === count ? { completion: "complete", knownCount: count }
          : { completion: "partial", nextCursor: String(end) })
      };
    };
    const controller = new FileLibraryExperienceController(new FileWorkspaceController({
      ...fileWorkspaceApi,
      locationList: async () => [],
      browseOpen: async () => ({
        sessionId, rootPathRef: { id: "root" },
        location: {
          ref: { kind: "ephemeral", browseSessionId: sessionId, locationId: "local" },
          displayName: "Test", kind: "local", availability: "available", freshness: "current",
          capabilities: {
            canBrowse: true, canReadMetadata: true, canPreview: false, canWatch: false,
            canRequestMaterialization: false, canAddToLibrary: false
          }
        }
      }),
      browseStartEnumeration: async ({ pageSize }) => page(0, pageSize),
      browseNextPage: async ({ cursor, pageSize }) => page(Number(cursor), pageSize),
      browseCancel: async () => undefined,
      browseReleasePage: async () => undefined,
      browseReleasePath: async () => undefined,
      browseDispose: async () => undefined
    }));
    await controller.openBrowse({ platform: "windows", routingHint: "test" });
    controller.setBrowseQuery({ text: "item", entryKind: "file", sort: { field: "name", direction: "asc", foldersFirst: true } });
    let source!: BrowseSourceOwner;
    const t = makeTranslator("en");
    function Probe() {
      source = useBrowseSourceOwner({ controller, state: controller.getState(), t });
      return null;
    }
    const root = createRoot(document.createElement("div"));
    try {
      await act(async () => { root.render(createElement(Probe)); });
      expect(sizes).toEqual([32]);
      const initial = source.entries;
      await act(async () => source.selectIds(["31", "0"]));
      let publishedRows = initial.length;
      while (source.hasMore && sizes.length < 500) {
        const before = source.loadedCount;
        await act(async () => { await source.loadNextPage(); });
        expect(source.loadedCount).toBeGreaterThan(before);
        publishedRows += source.loadedCount;
      }
      expect(source.knownCount).toBe(count);
      expect(source.loadedCount).toBe(count);
      expect(initial).toHaveLength(32);
      expect(source.entries[31]).toBe(initial[31]);
      expect(source.selectedEntryRefs).toEqual([initial[0].entryRef, initial[31].entryRef]);
      expect(Math.max(...sizes)).toBeLessThanOrEqual(256);
      // Publishing every 32 rows would materialize 156,300,000 array slots.
      expect(publishedRows).toBeLessThan(20_000_000);
      await act(async () => source.selectCurrentPage());
      expect(source.selectedEntryRefs.map(ref => ref.entryId)).toEqual(source.currentPageIds);
      expect(source.currentPageIds.at(-1)).toBe("99999");
    } finally {
      await act(async () => root.unmount());
      await controller.dispose();
    }
  });
});
