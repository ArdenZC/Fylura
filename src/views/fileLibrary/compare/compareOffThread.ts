import { compareInTurns, type ComparisonRow, type Difference } from "./compareFolders";
import type { BrowsePresentationEntry as Entry } from "../presentation/contracts";

/** One worker per active comparison. Preserve the original pane refs for actions. */
export function compareOffThread(signal: AbortSignal, left: readonly Entry[], right: readonly Entry[], modified: boolean) {
  if (left.length + right.length < 4096 || typeof Worker === "undefined") return compareInTurns(signal, left, right, modified);
  signal.throwIfAborted();
  const worker = new Worker(new URL("./comparison.worker.ts", import.meta.url), { type: "module" });
  const rows: ComparisonRow[] = [];
  let side = 0, offset = 0;
  const entries = [left, right];
  let abort: () => void;
  return new Promise<ComparisonRow[]>((resolve, reject) => {
    abort = () => reject(signal.reason);
    signal.addEventListener("abort", abort, { once: true });
    function next() {
      while (side < 2 && offset >= entries[side].length) { side++; offset = 0; }
      if (side === 2) { worker.postMessage({ modified }); return; }
      const page = entries[side].slice(offset, offset + 2048).map(({ displayName, entryKind, size, modifiedAt, entryRef, renderKey }) => ({
        index: offset++, displayName, entryKind, size, modifiedAt, entryRef, renderKey, source: "browse"
      }));
      worker.postMessage({ side, entries: page });
    }
    worker.onerror = () => reject(Error("comparison worker unavailable"));
    worker.onmessageerror = () => reject(Error("comparison page unavailable"));
    worker.onmessage = ({ data }: MessageEvent<"next" | "done" | [number, number, Difference][]>) => {
      if (data === "next") { next(); return; }
      if (data === "done") { resolve(rows); return; }
      for (const [i, j, status] of data) {
        const a = left[i], b = right[j];
        rows.push({ key: i + ":" + j, name: (a ?? b).displayName, left: a, right: b, status });
      }
    };
    next();
  }).finally(() => {
    worker.terminate();
    signal.removeEventListener("abort", abort);
  });
}
