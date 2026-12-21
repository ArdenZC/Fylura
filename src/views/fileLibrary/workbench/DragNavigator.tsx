import { Folder } from "lucide-react";
import { createPortal } from "react-dom";
import { fileWorkspaceApi } from "../../../api/fileWorkspaceApi";
import type { BrowseEntry, BrowsePathRef } from "../../../types/fileWorkspace";
import type { Translator } from "../../../types/ui";
import { useFileManagementStore } from "../management/fileManagementStore";
import type { WorkbenchPane } from "./workbenchModel";

export interface HoverDirectory {
  sessionId: string;
  pathRef: BrowsePathRef;
  label: string;
  pane: WorkbenchPane;
  current: () => boolean;
  tabPath?: string;
}

interface Flyout {
  id: string;
  x: number;
  y: number;
  label: string;
  tabPath?: string;
  rows?: BrowseEntry[];
  failed?: boolean;
  partial?: boolean;
}

function dispose(sessionId: string) {
  void fileWorkspaceApi.browseDispose({ sessionId }).catch(() => undefined);
}

/** One transient directory per pointer. Never navigate or re-enumerate a pane. */
export class DragNavigator {
  private timer?: number;
  private pending?: HoverDirectory;
  private opened?: HoverDirectory;
  private sessionId?: string;
  private view?: Flyout;
  private serial = 0;
  private lastX = 0;
  private lastY = 0;

  constructor(private publish: (view: Flyout | null) => void) {}

  hover(dir: HoverDirectory | undefined, x: number, y: number) {
    this.lastX = x;
    this.lastY = y;
    const matches = (other?: HoverDirectory) => dir && other &&
      other.sessionId === dir.sessionId && other.pathRef.id === dir.pathRef.id;
    if (matches(this.pending)) return;
    window.clearTimeout(this.timer);
    this.pending = undefined;
    if (!dir || matches(this.opened)) return;
    this.pending = dir;
    this.timer = window.setTimeout(() => {
      this.pending = undefined;
      if (!dir.current()) return;
      void this.open(dir, this.lastX, this.lastY);
    }, 600);
  }

  private async open(dir: HoverDirectory, x: number, y: number) {
    const generation = ++this.serial;
    const previous = this.sessionId;
    this.sessionId = undefined;
    this.opened = dir;
    const width = Math.min(272, window.innerWidth - 16);
    const left = x + width + 12 <= window.innerWidth ? x + 6 : Math.max(8, x - width - 6);
    const view = { id: String(generation), label: dir.label, tabPath: dir.tabPath,
      x: left, y: Math.max(8, Math.min(y - 18, window.innerHeight - 292)) };
    this.publish(this.view = view);
    let created: string | undefined;
    let registered = false;
    try {
      const branch = await fileWorkspaceApi.browseBranch({ sessionId: dir.sessionId, pathRef: dir.pathRef });
      created = branch.sessionId;
      if (generation !== this.serial || !dir.current()) return;
      this.sessionId = created;
      registered = true;
      const page = await fileWorkspaceApi.browseStartEnumeration({
        sessionId: created, requestId: crypto.randomUUID(), pathRef: branch.rootPathRef,
        query: { entryKind: "directory", text: null }, pageSize: 64
      });
      if (generation !== this.serial || !dir.current()) return;
      this.publish(this.view = { ...view, rows: page.entries.filter(row => row.kind === "directory" && !row.isHidden),
        partial: page.completion !== "complete" || !!page.skippedEntries });
    } catch {
      if (generation === this.serial) this.publish(this.view = { ...view, failed: true });
    } finally {
      if (previous) dispose(previous);
      if (created && !registered) dispose(created);
      else if (created && generation === this.serial && !this.view?.rows) {
        this.sessionId = undefined;
        dispose(created);
      }
    }
  }

  resolve(element: Element) {
    const flyout = element.closest<HTMLElement>("[data-drag-navigator]");
    const dir = this.opened;
    const view = this.view;
    if (!flyout || !dir || !view?.rows || flyout.dataset.dragNavigator !== view.id || !dir.current()) return;
    const item = element.closest<HTMLElement>("[data-drag-item]")?.dataset.dragItem;
    if (item === "tab" && dir.tabPath) return { dir, tabPath: dir.tabPath };
    const row = view.rows.find(entry => entry.ref.entryId === item);
    if (row && row.ref.browseSessionId === this.sessionId) return { dir, row };
  }

  close(keepForTransfer = false) {
    window.clearTimeout(this.timer);
    this.serial++;
    this.opened = this.pending = undefined;
    if (this.view) this.publish(null);
    this.view = undefined;
    const id = this.sessionId;
    this.sessionId = undefined;
    if (!id) return;
    if (!keepForTransfer) { dispose(id); return; }
    // Preview and conflict retries resolve the ephemeral entry again. Release
    // when the pending handoff and its active task have both left the store.
    let released = false;
    const unsubscribe = useFileManagementStore.subscribe(() => queueMicrotask(() => {
      if (released) return;
      const state = useFileManagementStore.getState();
      if (state.pendingTransfer?.destinationEntry?.browseSessionId === id ||
          state.activeTransferTask?.intent.destinationEntry?.browseSessionId === id) return;
      released = true;
      unsubscribe();
      dispose(id);
    }));
  }
}

export function DragNavigatorView({ view, t }: { view: Flyout; t: Translator }) {
  return createPortal(<div data-drag-navigator={view.id} role="status"
    style={{ left: view.x, top: view.y, width: "min(272px, calc(100vw - 16px))" }}
    className="fixed z-50 max-h-[min(276px,80vh)] select-none overflow-y-auto rounded-xl border border-[var(--zc-border)] bg-[var(--zc-surface)] p-2 text-xs text-[var(--zc-text-primary)] shadow-lg">
    <div data-drag-item={view.tabPath && view.rows ? "tab" : undefined}
      className="truncate rounded-md bg-[var(--zc-surface-hover)] p-2 font-medium">{view.label}</div>
    {view.rows?.map(row => <div key={row.ref.entryId} data-drag-item={row.ref.entryId}
      className="flex items-center gap-2 rounded-md p-2 hover:bg-[var(--zc-primary-soft)]">
      <Folder size={15} aria-hidden="true"/><span className="truncate">{row.name}</span>
    </div>)}
    <p className="px-2 py-1 text-[var(--zc-text-secondary)]">
      {t(view.failed ? "browseEnumerationFailedTitle" : !view.rows ? "browseEnumerationLoading" :
        view.partial ? "wbHoverPartial" : !view.rows.length ? "wbHoverEmpty" : "wbHoverHint")}
    </p>
  </div>, document.body);
}

export type DragNavigatorState = Flyout | null;
