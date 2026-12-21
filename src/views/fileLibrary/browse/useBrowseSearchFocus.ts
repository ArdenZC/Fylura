import { useCallback, useRef, useState } from "react";
import type { BrowseOpenResponse, BrowsePage, BrowseSearchFocus } from "../../../types/fileWorkspace";

// Use existing bounded pages, leaving the normal scroll cursor and row order intact.
// Stop automatic work even when a very large or remote folder keeps returning pages.
const MAX_SEARCH_ROWS = 10_000;
const MAX_SEARCH_PAGES = 144; // includes empty pages during the full sort scan
const SEARCH_TIME_MS = 5_000;

export type SearchFocusState = BrowseSearchFocus["state"] | "hidden" | "limit";

export function useBrowseSearchFocus() {
  const [state, setState] = useState<SearchFocusState | null>(null);
  const intent = useRef<{
    admission: BrowseOpenResponse;
    generation: number;
    pages: number;
    rows: number;
    deadline: number;
  } | null>(null);

  const finish = useCallback((result: SearchFocusState | null = null) => {
    intent.current = null;
    setState(result);
  }, []);

  const begin = useCallback((generation: number, admission?: BrowseOpenResponse) => {
    const focus = admission?.initialPage?.searchFocus;
    if (!admission || (!focus && !admission.focusEntryRef)) return finish();
    if (focus && focus.state !== "pending" && focus.state !== "found") return finish(focus.state);
    intent.current = { admission, generation, pages: 0, rows: 0, deadline: performance.now() + SEARCH_TIME_MS };
    setState("pending");
  }, [finish]);

  const pageSize = useCallback((generation: number, rows = 0, pages = 0) => {
    const current = intent.current;
    if (!current || current.generation !== generation || current.pages + pages >= MAX_SEARCH_PAGES
      || performance.now() >= current.deadline) return 0;
    return Math.max(0, Math.min(256, MAX_SEARCH_ROWS - current.rows - rows));
  }, []);

  const observe = useCallback((page: BrowsePage, generation: number, showHidden: boolean) => {
    const current = intent.current;
    if (!current || current.generation !== generation || current.admission.sessionId !== page.sessionId) return;
    const result = page.searchFocus;
    if (result?.state === "pending") {
      if (!page.nextCursor) return finish("unavailable");
      current.rows += page.entries.length;
      current.pages++;
      if (!pageSize(generation)) finish("limit");
      return;
    }
    if (result && result.state !== "found") return finish(result.state);
    // The old admission ref is valid only on that exact page. A retained sort
    // creates different opaque IDs, even if the same names happen to appear.
    const ref = result?.entryRef ?? (page === current.admission.initialPage ? current.admission.focusEntryRef : undefined);
    if (!ref || ref.browseSessionId !== page.sessionId) return finish("unavailable");
    const row = page.entries.find(entry => entry.ref.browseSessionId === page.sessionId && entry.ref.entryId === ref.entryId);
    if (!row) return finish("unavailable");
    if (row.isHidden && !showHidden) return finish("hidden");
    finish("found");
    return row.ref.entryId;
  }, [finish, pageSize]);

  return { state, begin, pageSize, observe, finish };
}
