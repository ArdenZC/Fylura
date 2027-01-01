import { compareOffThread } from "./compareOffThread";
import { fileWorkspaceApi as api } from "../../../api/fileWorkspaceApi";
import type { BrowsePathRef, BrowsePage } from "../../../types/fileWorkspace";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { adaptBrowseEntry } from "../presentation/adapters";
import type { BrowsePresentationEntry as Entry } from "../presentation/contracts";
import { type ComparisonRow } from "./compareFolders";

type Folder = { sessionId: string; pathRef: BrowsePathRef };
type Pair = [Folder | undefined, Folder | undefined];
const privateFolder = /^\.(fylura|zen-canvas)-(trash|retirement)$/i;
const maxRows = 200_000;

async function readFolder(folder: Folder | undefined, signal: AbortSignal, budget: number) {
  const entries: Entry[] = [];
  if (!folder) return { entries, skipped: false };
  const { sessionId, pathRef } = folder;
  const requestId = crypto.randomUUID();
  let cursor: string | undefined;
  let skipped = false;
  let enumeration: string | undefined;
  const cursors = new Set<string>();
  const cancel = () => { void api.browseCancel({ sessionId, requestId }).catch(() => undefined); };
  signal.addEventListener("abort", cancel, { once: true });
  try {
    do {
      signal.throwIfAborted();
      const page: BrowsePage = cursor
        ? await api.browseNextPage({ sessionId, cursor, pageSize: 256 })
        : await api.browseStartEnumeration({ sessionId, pathRef, requestId, pageSize: 256, query: { text: null, entryKind: "all" } });
      if (page.sessionId !== sessionId || page.requestId !== requestId ||
          (enumeration && enumeration !== page.enumerationId) ||
          (page.nextCursor && cursors.has(page.nextCursor)) || cursors.size >= 8192) throw Error("stale");
      enumeration = page.enumerationId;
      if (page.nextCursor) cursors.add(page.nextCursor);
      if (entries.length + page.entries.length > budget) throw Error("capacity");
      skipped ||= !!page.skippedEntries;
      for (const item of page.entries) {
        if (item.isHidden || (item.kind === "directory" && privateFolder.test(item.name))) { skipped = true; continue; }
        entries.push(adaptBrowseEntry(item));
      }
      cursor = page.nextCursor;
      if (!cursor && page.completion !== "complete") throw Error("incomplete");
    } while (cursor);
    return { entries, skipped };
  } catch (error) {
    if (signal.aborted || (error instanceof Error && error.message === "capacity")) throw error;
    return { entries: [], skipped: true };
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

export async function inspectRows(rows: ComparisonRow[], content: boolean, signal: AbortSignal, progress: (n: number) => void, first?: (page: ComparisonRow[]) => void) {
  let done = 0;
  for (const row of rows) {
    signal.throwIfAborted();
    const { left, right } = row;
    if (left && right && left.entryKind !== right.entryKind) row.status = "conflict";
    else if (row.status !== "conflict" && content && left?.entryKind === "file" && right?.entryKind === "file") {
      row.status = left.materialization !== "local" || right.materialization !== "local" ? "unknown"
        : left.size !== undefined && right.size !== undefined && left.size !== right.size ? "different"
        : await api.compareContent(left.entryRef, right.entryRef, signal).catch(() => "unknown" as const);
    }
    signal.throwIfAborted();
    done++;
    if (content && (done === 1 || done === 40)) first?.(rows.slice(0, done));
    if (done % 64 === 0) progress(done);
  }
}

// A Browse session has exactly one active enumeration. Never supersede a live pane.
// Keep only child path pins between generations and dispose both private sessions on every exit.
export async function compareTree(sources: BrowseSourceOwner[], modified: boolean, content: boolean, signal: AbortSignal, progress: (n: number) => void, first?: (page: ComparisonRow[]) => void) {
  const roots: Pair = [undefined, undefined];
  const results: ComparisonRow[] = [];
  let partial = false;
  try {
    for (const [i, source] of sources.entries()) {
      signal.throwIfAborted();
      if (!source.browse || source.currentPathRef?.id !== source.browse.rootPathRef.id) throw Error("root");
      const session = await api.locationBrowse({ location: source.browse.location.ref });
      roots[i] = { sessionId: session.sessionId, pathRef: session.rootPathRef };
    }
    const stack = [{ folders: roots, prefix: "", depth: 0 }];
    while (stack.length) {
      signal.throwIfAborted();
      const { folders, prefix, depth } = stack.pop()!;
      const a = await readFolder(folders[0], signal, maxRows - results.length);
      const b = await readFolder(folders[1], signal, maxRows - results.length);
      partial ||= a.skipped || b.skipped;
      const publish = (page: ComparisonRow[]) => {
        if (results.length || !first || signal.aborted) return;
        first(page.map(row => ({
          key: JSON.stringify([prefix, row.key]), name: prefix + row.name,
          status: (!row.left && a.skipped) || (!row.right && b.skipped) ? "unknown"
            : row.left && row.right && row.left.entryKind !== row.right.entryKind ? "conflict" : row.status
        })));
      };
      const rows = await compareOffThread(signal, a.entries, b.entries, modified, content ? undefined : publish);
      if (results.length + rows.length > maxRows) throw Error("capacity");
      await inspectRows(rows, content, signal, n => progress(results.length + n), publish);
      if (rows.length && !content) publish(rows.slice(0, 40));
      for (const row of rows) {
        signal.throwIfAborted();
        row.name = prefix + row.name;
        row.key = JSON.stringify([prefix, row.key]);
        if ((!row.left && a.skipped) || (!row.right && b.skipped)) row.status = "unknown";
        if (row.status !== "unknown" && row.status !== "conflict" && (row.left?.entryKind === "directory" || row.right?.entryKind === "directory")) {
          const child: Pair = [undefined, undefined];
          try {
            for (const [i, entry] of [row.left, row.right].entries()) {
              if (!entry) continue;
              if (depth >= 128 || !entry.pathRef || entry.materialization !== "local") throw Error("boundary");
              const pin = { sessionId: folders[i]!.sessionId, pathRef: entry.pathRef };
              await api.browseRetainPath(pin);
              child[i] = pin;
            }
            stack.push({ folders: child, prefix: row.name + "/", depth: depth + 1 });
          } catch { row.status = "unknown"; partial = true; }
        }
        // Nested results are observations only. Never forward released refs to selection or Transfer.
        results.push({ key: row.key, name: row.name, status: row.status,
          ...(depth ? {} : { rootObservation: [row.left, row.right].map(item => item && ({
            kind: item.entryKind, size: item.size, modifiedAt: item.modifiedAt, materialization: item.materialization
          })) })
        });
      }
      if (results.length > 0 && results.length <= 40) first?.(results.slice());
      progress(results.length);
      if (depth) for (const folder of folders) if (folder) await api.browseReleasePath(folder);
    }
    return { rows: results, partial };
  } finally {
    await Promise.allSettled(roots.map(root => root && api.browseDispose({ sessionId: root.sessionId })));
  }
}
