import { compareOffThread } from "./compareOffThread";
import { useEffect, useMemo, useState } from "react";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { compareFolders, type ComparisonRow } from "./compareFolders";
import { compareTree, inspectRows } from "./deepComparison";

type Result = { rows: ComparisonRow[]; partial: boolean };
export function useComparison(left: BrowseSourceOwner | undefined, right: BrowseSourceOwner | undefined,
  ready: boolean, modified: boolean, content: boolean, recursive: boolean, incomplete: boolean) {
  const a = left?.entries, b = right?.entries;
  // Surface objects also change on focus and selection. Only invalidate on comparison inputs.
  const input = useMemo(() => ready && a && b ? { a, b, modified, content, recursive, incomplete } : null,
    [ready, a, b, modified, content, recursive, incomplete, left?.sessionId, right?.sessionId, left?.currentPathRef?.id, right?.currentPathRef?.id]);
  const [job, setJob] = useState<{ input: typeof input; first?: ComparisonRow[]; result?: Result; failed?: boolean; count: number }>();
  const quick = useMemo(() => input && !input.recursive && !input.content && input.a.length + input.b.length <= 2048
    ? compareFolders(input.a, input.b, input.modified) : null, [input]);
  useEffect(() => {
    if (!input || quick || !left || !right) { setJob(undefined); return; }
    const controller = new AbortController();
    const { signal } = controller;
    let last = 0;
    let first: ComparisonRow[] | undefined;
    function publish(page: ComparisonRow[]) {
      if (signal.aborted || !page.length) return;
      first = page;
      setJob({ input, first, count: page.length });
    }
    function progress(count: number) {
      if (!signal.aborted && performance.now() - last > 120) {
        last = performance.now();
        setJob({ input, first, count });
      }
    }
    async function run() {
      if (recursive) return compareTree([left!, right!], modified, content, signal, progress, publish);
      const rows = await compareOffThread(signal, input!.a, input!.b, modified, content ? undefined : publish);
      await inspectRows(rows, content, signal, progress, publish);
      return { rows, partial: false };
    }
    setJob({ input, count: 0 });
    void run().then(result => {
      if (!signal.aborted) setJob({ input, result, count: result.rows.length });
    }, () => { if (!signal.aborted) setJob({ input, failed: true, count: 0 }); });
    return () => controller.abort();
  }, [input, quick]);
  const current = job?.input === input ? job : undefined;
  const rows = useMemo(() => {
    const items = quick ?? current?.result?.rows ?? current?.first ?? [];
    if (recursive || (!quick && !incomplete && current?.result)) return items;
    return items.map(row => {
      if (incomplete && (!row.left || !row.right)) return { ...row, status: "unknown" as const };
      if (row.left && row.right && row.left.entryKind !== row.right.entryKind) return { ...row, status: "conflict" as const };
      return row;
    });
  }, [quick, current?.result, current?.first, incomplete, recursive]);
  return { rows, done: !!(quick || current?.result), partial: current?.result?.partial, failed: current?.failed, count: current?.count ?? 0 };
}
