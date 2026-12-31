import { compareInTurns, pairRow, type ComparisonRow } from "./compareFolders";
import type { BrowsePresentationEntry as Entry } from "../presentation/contracts";

/** One worker per active comparison. Preserve the original pane refs for actions. */
export function compareOffThread(signal: AbortSignal, left: readonly Entry[], right: readonly Entry[], modified: boolean, first?: (page: ComparisonRow[]) => void) {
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
      const names = entries[side].slice(offset, offset + 2048).map(entry => entry.displayName);
      offset += names.length;
      worker.postMessage({ side, names });
    }
    worker.onerror = () => reject(Error("comparison worker unavailable"));
    worker.onmessageerror = () => reject(Error("comparison page unavailable"));
    worker.onmessage = ({ data }: MessageEvent<"next" | "more" | "done" | Int32Array>) => {
      if (data === "more") { worker.postMessage({ resume: true }); return; }
      if (data === "next") { next(); return; }
      if (data === "done") { resolve(rows); return; }
      const initial = rows.length === 0;
      for (let k = 0; k < data.length; k += 3) {
        rows.push(pairRow(left[data[k]], right[data[k + 1]], data[k + 2] === 2 ? 2 : data[k + 2] ? 1 : 0, modified));
      }
      if (initial) first?.(rows.slice(0, 40));
    };
    next();
  }).finally(() => {
    worker.terminate();
    signal.removeEventListener("abort", abort);
  });
}
