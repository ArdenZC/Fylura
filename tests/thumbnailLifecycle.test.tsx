// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { FileWorkspaceController } from "../src/fileWorkspace";
import type { ThumbnailArtifact, ThumbnailRequest } from "../src/types/fileWorkspace";
import { useEntryThumbnail } from "../src/views/fileLibrary/list/SharedFileGrid";
import {
  createThumbnailBlobUrl, MAX_SETTLING_THUMBNAIL_BYTES, releaseThumbnailBlobUrl, THUMBNAIL_BLOB_SETTLE_TIMEOUT_MS
} from "../src/views/fileLibrary/list/thumbnailBlobUrl";
import { MAX_CONCURRENT_THUMBNAIL_REQUESTS, type ThumbnailPriority } from "../src/views/fileLibrary/list/thumbnailLoadQueue";
import { adaptBrowseEntry } from "../src/views/fileLibrary/presentation/adapters";
import { PaneContext, type PaneContextValue } from "../src/views/fileLibrary/workbench/PaneContext";

const artifact = { cacheKey: "example", bytes: new Uint8Array([1, 2, 3]) };
const revoke = vi.fn();
const create = vi.fn((): string => `blob:thumb-${create.mock.calls.length}`);
const probes: Probe[] = [];
class Probe {
  src = "";
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor() { probes.push(this); }
}

let host: HTMLElement;
let root: Root;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("URL", { createObjectURL: create, revokeObjectURL: revoke });
  vi.stubGlobal("Image", Probe);
  host = document.createElement("div");
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  for (const probe of probes) probe.onerror?.();
  probes.length = 0;
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

it("evicts only detached URLs by encoded bytes and returns the full budget on every settlement path", () => {
  vi.useFakeTimers();
  const mounted = createThumbnailBlobUrl(artifact.bytes);
  const quarter = new Uint8Array(MAX_SETTLING_THUMBNAIL_BYTES / 4);
  const detach = (bytes = quarter) => releaseThumbnailBlobUrl(createThumbnailBlobUrl(bytes), false);
  for (let i = 0; i < 4; i++) detach();
  const late = probes[0].onload;
  expect(revoke).not.toHaveBeenCalled();
  detach(new Uint8Array(quarter.length * 2));
  expect(revoke.mock.calls).toEqual([[probes[0].src], [probes[1].src]]);
  late?.();
  probes[2].onload?.();
  probes[3].onerror?.();
  releaseThumbnailBlobUrl(probes[4].src, true);
  expect(revoke).toHaveBeenCalledTimes(5);
  for (let i = 0; i < 4; i++) detach();
  expect(revoke).toHaveBeenCalledTimes(5);
  vi.advanceTimersByTime(THUMBNAIL_BLOB_SETTLE_TIMEOUT_MS);
  expect(revoke).toHaveBeenCalledTimes(9);
  expect(revoke).not.toHaveBeenCalledWith(mounted);
  releaseThumbnailBlobUrl(mounted, true);
  expect(revoke).toHaveBeenCalledTimes(10);
});

interface Cell {
  id: string;
  pane: string;
  priority?: ThumbnailPriority;
}

function Thumbnail({ cell, controller }: { cell: Cell; controller: FileWorkspaceController }) {
  const entry = adaptBrowseEntry({
    ref: { kind: "ephemeral", browseSessionId: cell.pane, entryId: cell.id },
    name: cell.id, displayPath: cell.id, kind: "file", materialization: "local"
  });
  const { thumbnail, settledImageUrlRef, setThumbnail } = useEntryThumbnail(controller, entry, "large", cell.priority);
  if (thumbnail.kind !== "ready") return thumbnail.kind;
  return <button onClick={() => {
    settledImageUrlRef.current = thumbnail.url;
    setThumbnail({ kind: "unavailable" });
  }}>{thumbnail.url}</button>;
}

function fixture() {
  const pending = new Map<string, (result: ThumbnailArtifact | null) => void>();
  const session = { requestEpoch: 1 };
  const cancel = vi.fn(async () => true);
  const request = vi.fn(({ source }: ThumbnailRequest) => new Promise<ThumbnailArtifact | null>(resolve => {
    if (source.kind === "ephemeral") pending.set(source.entryId, resolve);
  }));
  const controller = { session, requestThumbnail: request, cancelThumbnail: cancel } as unknown as FileWorkspaceController;
  const render = (cells: Cell[]) => act(async () => root.render(cells.map(cell =>
    <PaneContext.Provider key={cell.id} value={{ id: cell.pane, visible: true } as PaneContextValue}>
      <Thumbnail cell={cell} controller={controller} />
    </PaneContext.Provider>
  )));
  const finish = (result: ThumbnailArtifact | null) => act(async () => {
    for (const resolve of pending.values()) resolve(result);
    pending.clear();
  });
  return { render, pending, request, cancel, finish, session };
}

it("shares slots fairly across four panes, drops obsolete rows, and holds cancelled slots until late IPC completes", async () => {
  const { render, pending, request, cancel, finish } = fixture();
  const cells: Cell[] = ["a", "b", "c", "d"].flatMap(pane =>
    Array.from({ length: 64 }, (_, i): Cell => ({ pane, id: pane + i, priority: i ? "visible" : "overscan" })));
  await render(cells);
  expect(pending.size).toBe(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
  expect([...pending.keys()]).toEqual(["a1", "b1", "c1", "d1"]);
  await render([{ id: "next", pane: "c" }]);
  expect(cancel).toHaveBeenCalledTimes(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
  expect(request).toHaveBeenCalledTimes(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
  await finish(artifact);
  expect(create).not.toHaveBeenCalled();
  expect([...pending.keys()]).toEqual(["next"]);
  await finish(artifact);
  expect(host.textContent).toBe("blob:thumb-1");
  await render([{ id: "next", pane: "c", priority: "overscan" }]);
  expect(host.textContent).toBe("blob:thumb-1");
  expect(pending.size).toBe(0);
  expect(revoke).not.toHaveBeenCalled();
  act(() => host.querySelector("button")!.click());
  expect(revoke).toHaveBeenCalledExactlyOnceWith("blob:thumb-1");
  await render([]);
  expect(revoke).toHaveBeenCalledTimes(1);
});

it("prefers inspector and visible rows over overscan and never starts queued demand in a new epoch", async () => {
  const { render, pending, finish, session, request } = fixture();
  const cells: Cell[] = Array.from({ length: 12 }, (_, i) => ({ pane: "a", id: String(i), priority: "overscan" }));
  await render([...cells, { pane: "b", id: "visible", priority: "visible" }, { pane: "c", id: "inspector" }]);
  expect([...pending.keys()].slice(0, 2)).toEqual(["inspector", "visible"]);
  session.requestEpoch++;
  await finish(artifact);
  expect(create).not.toHaveBeenCalled();
  expect(pending.size).toBe(0);
  expect(request).toHaveBeenCalledTimes(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
});

it("promotes newly visible queued cells without restarting requests and drains all slots when rows unmount", async () => {
  const { render, pending, finish, request, cancel } = fixture();
  const cells: Cell[] = Array.from({ length: 12 }, (_, i) => ({ pane: "a", id: String(i), priority: "overscan" }));
  await render(cells);
  await render(cells.map(cell => cell.id === "11" ? { ...cell, priority: "visible" } : cell));
  expect(request).toHaveBeenCalledTimes(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
  expect(cancel).not.toHaveBeenCalled();
  await finish(null);
  expect([...pending.keys()][0]).toBe("11");
  await render([]);
  await finish(artifact);
  expect(create).not.toHaveBeenCalled();
  expect(pending.size).toBe(0);
  expect(cancel).toHaveBeenCalledTimes(MAX_CONCURRENT_THUMBNAIL_REQUESTS);
});
