import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { createPortal } from "react-dom";
import { transferSourceContextKey, useFileManagementStore } from "../management/fileManagementStore";
import { usePane } from "../workbench/PaneContext";
import type { BrowseSourceOwner } from "./browseSourceOwner";

const RENAME_PAUSE_MS = 500;
const ROW = "[data-browse-entry-id],[data-browse-grid-entry-id]";

interface Edit {
  anchor: HTMLElement;
  name: string;
  directory: boolean;
  paneId: string;
  sourceContextKey: string;
}

// A renderer gesture can request the normal rename flow only for the exact
// current single selection. The toolbar captures and revalidates its ticket.
function currentSelection(paneId: string, anchor: HTMLElement) {
  const store = useFileManagementStore.getState();
  const surface = store.surfaces[paneId]?.read();
  const row = anchor.closest<HTMLElement>(ROW);
  const ref = surface?.refs?.[0];
  if (!anchor.isConnected || !row || !anchor.getClientRects().length ||
      store.activePaneId !== paneId || store.pendingAction || store.transferActive || store.transferOpen ||
      !surface?.visible || surface.count !== 1 || surface.directorySelection ||
      ref?.kind !== "ephemeral" || ref.entryId !== (row.dataset.browseEntryId ?? row.dataset.browseGridEntryId) ||
      !surface.browseSource?.checkSelectedRow) return null;
  const entry = surface.browseSource.entries.find(item => item.entryRef.entryId === ref.entryId &&
    item.entryRef.browseSessionId === ref.browseSessionId);
  const sourceContextKey = transferSourceContextKey(surface);
  if (!entry || !sourceContextKey) return null;
  return { anchor, paneId, name: entry.displayName, directory: entry.entryKind === "directory", sourceContextKey };
}

export function useBrowseInlineRename(source: BrowseSourceOwner, view: string, label: string) {
  const pane = usePane();
  const paneId = pane?.id;
  const active = pane?.focused && pane.visible;
  const last = useRef<{ row: HTMLElement; time: number } | null>(null);
  const [pending, setPending] = useState<Edit | null>(null);
  const [edit, setEdit] = useState<Edit | null>(null);
  const input = useRef<HTMLInputElement>(null);

  useLayoutEffect(() => {
    last.current = null;
    setEdit(null);
    setPending(null);
  }, [active, view, source.sessionId, source.currentPathRef?.id]);

  useEffect(() => {
    if (!pending && !edit) return;
    const cancel = () => { setPending(null); setEdit(null); };
    const controller = new AbortController();
    const options = { capture: true, signal: controller.signal };
    for (const type of ["resize", "blur", "scroll"] as const) {
      window.addEventListener(type, cancel, { ...options, capture: type === "scroll" });
    }
    let timer: number | undefined;
    if (pending) {
      // A new pointer down cancels the edit before any double-click opens.
      window.addEventListener("pointerdown", cancel, options);
      window.addEventListener("keydown", cancel, options);
      timer = window.setTimeout(() => {
        setPending(null);
        const current = currentSelection(pending.paneId, pending.anchor);
        if (current?.sourceContextKey === pending.sourceContextKey && current.name === pending.name &&
            !document.querySelector('[aria-modal="true"]')) setEdit(current);
      }, RENAME_PAUSE_MS);
    }
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [pending, edit]);

  useLayoutEffect(() => {
    if (!edit || !input.current) return;
    const dot = edit.name.lastIndexOf(".");
    input.current.focus({ preventScroll: true });
    input.current.setSelectionRange(0, !edit.directory && dot > 0 && dot < edit.name.length - 1 ? dot : edit.name.length);
  }, [edit]);

  function onClick(event: MouseEvent<HTMLElement>) {
    const previous = last.current;
    last.current = null;
    if (!paneId || !active || event.button !== 0 || event.detail !== 1 ||
        event.ctrlKey || event.shiftKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    const row = event.target instanceof Element ? event.target.closest<HTMLElement>(ROW) : null;
    // Workbench drag capture can retarget the click to the enclosing row.
    const hit = document.elementFromPoint(event.clientX, event.clientY);
    if (!row || hit?.closest(ROW) !== row || hit.closest("[data-row-select-toggle],.shared-file-list-open-folder")) return;
    last.current = { row, time: event.timeStamp };
    if (row !== previous?.row || event.timeStamp - previous.time < RENAME_PAUSE_MS) return;
    const anchor = hit.closest<HTMLElement>("[data-entry-name]");
    if (!anchor) return;
    const target = currentSelection(paneId, anchor);
    if (target) { setPending(target); last.current = null; }
  }

  function finish(commit: boolean) {
    if (!edit) return;
    const name = input.current?.value.trim();
    const current = currentSelection(edit.paneId, edit.anchor);
    setEdit(null);
    edit.anchor.closest<HTMLElement>('[data-browse-list],[data-browse-grid],button.browse-column-row')?.focus({ preventScroll: true });
    if (commit && name && name !== edit.name && current?.sourceContextKey === edit.sourceContextKey && current.name === edit.name) {
      useFileManagementStore.getState().requestAction({
        kind: "inline_rename", paneId: edit.paneId, sourceContextKey: edit.sourceContextKey,
        originalName: edit.name, newName: name
      });
    }
  }

  const rect = edit?.anchor.getBoundingClientRect();
  const editor = edit && rect && active && edit.anchor.isConnected ? createPortal(
    <input ref={input} className="fm-inline-rename" aria-label={label} defaultValue={edit.name}
      style={{ left: Math.max(4, Math.min(rect.left - 5, window.innerWidth - 190)),
        top: Math.max(4, Math.min(rect.top - 4, window.innerHeight - 34)),
        width: Math.max(176, Math.min(rect.width + 28, 460, window.innerWidth - rect.left)) }}
      onBlur={() => setEdit(null)}
      onKeyDown={event => {
        event.stopPropagation();
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === "Escape" || event.key === "Enter") {
          event.preventDefault();
          finish(event.key === "Enter");
        }
      }} />, document.body
  ) : null;
  return { onClick, editor };
}
