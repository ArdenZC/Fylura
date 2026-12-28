import { SELECTED_PREVIEW_LIMIT } from "../preview/useSelectedPreview";
import { useEffect, useState } from "react";
import { buttonSecondary } from "../../../utils/tw";
import type { Translator } from "../../../types/ui";
import { File, Folder, Info, X } from "lucide-react";
import { SideSheet } from "../../shared/ui";
import { libraryRevealLabel, materializationLabel } from "../presentation/fileLibraryPresentation";
import { entryTypeLabel } from "../presentation/entryTypeLabel";
import { FileLibraryInspector } from "../../vault/components/FileLibraryInspector";
import { formatBytes, formatBytesCompact, formatDateOnly, formatRelativeDate } from "../../../utils/format";
import { cn } from "../../../utils/tw";
import { useContextPanelPresentation } from "./contextPanelPresentation";
import { restoreFileLibraryFocus } from "../fileLibraryInteraction";
import {
  browseSelectedSummaryText,
  type BrowseContextProjection,
  type ContextPanelProjection
} from "./contextPanelProjection";
import { InspectorArtwork } from "./InspectorArtwork";
import { BatchTags } from "./BatchTags";
import { BrowsePersonalMarksSection } from "./BrowsePersonalMarksSection";

/** Keeps the 980px minimum window on the modal sheet; 1024px+ splits inline. */
function useInlineContextWidth() {
  const [wide, setWide] = useState(() => typeof window === "undefined" || window.innerWidth >= 1024);
  useEffect(() => {
    if (typeof window === "undefined") return undefined;
    const update = () => setWide(window.innerWidth >= 1024);
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, []);
  return wide;
}

export function ContextPanel({
  idleGridFolder,
  projection,
  open,
  onClose,
  restoreFocus
}: {
  idleGridFolder?: string;
  projection: ContextPanelProjection;
  open: boolean;
  onClose: () => void;
  restoreFocus: () => HTMLElement | null;
}) {
  const { layout, paneOverlay } = useContextPanelPresentation();
  const wideEnoughForInline = useInlineContextWidth();
  const usePaneOverlay = paneOverlay && layout !== "large";
  // A 1024px+ medium window has room for the prototype's inline 260px
  // inspector; the 980px minimum, compact layouts and pane overlays keep the
  // modal sheet.
  const inline = layout === "large" || (layout === "medium" && wideEnoughForInline && !paneOverlay);
  // Reflowing the grid between the first and second clicks can move a
  // folder out from under the pointer. Keep an open dock the same width.
  const showFolder = projection.kind === "none" && projection.source === "browse"
    && inline && !usePaneOverlay && Boolean(idleGridFolder);
  if (!open || (projection.kind === "none" && !showFolder)) return null;

  const title = contextTitle(projection);
  const description = contextDescription(projection);
  const closeLabel = contextCloseLabel(projection);
  const closePanel = () => {
    onClose();
    if (inline || usePaneOverlay) restoreFileLibraryFocus(restoreFocus);
  };

  /* v3.44 的检查器是「预览块 → 标题 → 动作 → 信息项」，动作用例跟着标题走，
     所以这里把动作从 content 顶部移到内容内部。 */
  const previewActions = (
    <SelectedPreviewActions
      key={projection.source === "library" ? projection.inspector.selectedFiles.slice(0, SELECTED_PREVIEW_LIMIT).map((file) => file.id).join("|") : projection.selectedEntries.slice(0, SELECTED_PREVIEW_LIMIT).map((entry) => entry.entryRef.entryId).join("|")}
      projection={projection}
    />
  );

  const content = (
    <div className="file-library-context-panel-content" data-file-library-context-content={showFolder ? "current-folder" : projection.kind}>
      {projection.source === "browse" && projection.actionError ? <p role="alert" className="p-3 text-sm text-[var(--zc-danger-text)]">{projection.actionError}</p> : null}
      {projection.source === "library"
        ? <>{previewActions}<FileLibraryInspector {...projection.inspector} showPrimaryFileActions={false} /></>
        : showFolder ? (
          <section className="file-library-context-content-inner">
            <div className="file-library-context-preview" data-kind="directory" aria-hidden="true">
              <Folder size={46} strokeWidth={1.25} />
            </div>
            <div className="file-library-context-entry-heading">
              <div className="min-w-0">
                <h2 className="break-words text-base font-semibold text-[var(--zc-text-primary)]">{idleGridFolder}</h2>
                <p className="mt-1 text-xs text-[var(--zc-text-secondary)]">{projection.t("browseCurrentFolder")}</p>
              </div>
            </div>
            <p className="text-xs text-[var(--zc-text-secondary)]">{projection.t("browseInspectorDescription")}</p>
          </section>
        ) : <BrowseContextContent projection={projection} actions={previewActions} />}
    </div>
  );

  if (inline || usePaneOverlay) {
    return (
      <aside
        className={cn(
          "file-library-context-panel",
          usePaneOverlay ? "file-library-context-panel-pane-overlay" : "file-library-context-panel-inline"
        )}
        aria-label={title}
        onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); closePanel(); } }}
        data-file-library-context-panel="true"
        data-file-library-context-source={projection.source}
        data-file-library-context-layout={usePaneOverlay ? "pane-overlay" : "inline"}
      >
        <header className="file-library-context-inline-header">
          <h2 className="text-sm font-semibold text-[var(--zc-text-primary)]">{title}</h2>
          <button
            type="button"
            className="file-library-context-close"
            aria-label={closeLabel}
            title={closeLabel}
            onClick={closePanel}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </header>
        {content}
      </aside>
    );
  }

  return (
    <SideSheet
      open
      title={title}
      description={description}
      onClose={closePanel}
      closeLabel={closeLabel}
      modalId="file-library-context-panel"
      restoreFocus={restoreFocus}
    >
      <div
        className="file-library-context-panel"
        data-file-library-context-panel="true"
        data-file-library-context-source={projection.source}
        data-file-library-context-layout="overlay"
      >
        {content}
      </div>
    </SideSheet>
  );
}

function BrowseContextContent({
  projection,
  actions
}: {
  projection: BrowseContextProjection;
  actions?: React.ReactNode;
}) {
  const { t } = projection;
  const selected = projection.selectedEntries[0];
  if (projection.kind === "inspector" && selected) {
    const isDirectory = selected.entryKind === "directory";
    const isArchive = /^(zip|tar|gz|7z|rar)$/i.test(selected.extension?.replace(/^\./, "") ?? "");
    const Icon = isDirectory ? Folder : isArchive ? ArchiveGlyph : File;
    const typeLabel = isDirectory ? t("browseFolder") : entryTypeLabel(selected, t("browseFile"), t);
    const extensionTag = isDirectory
      ? t("browseFolder")
      : (selected.extension ?? "").replace(/^\./, "").toUpperCase();
    const nonLocalMaterialization = Boolean(
      selected.materialization
        && selected.materialization !== "local"
        && selected.materialization !== "unknown"
    );
    const hasLocationWarning = projection.locationAvailability && projection.locationAvailability !== "available";
    const availabilityValue = projection.locationAvailabilityLabel ?? t("browseLocationUnknown");
    return (
      <section className="file-library-context-content-inner" aria-labelledby="file-library-context-entry-title">
        {/* 预览块是检查器的视觉主体（原型 150px 高、r14） */}
        <div className="file-library-context-preview" data-kind={selected.entryKind}>
          <InspectorArtwork
            t={t}
            entry={selected}
            available={!hasLocationWarning}
            fallback={<Icon size={46} strokeWidth={1.25} />}
          />
          {extensionTag ? <span aria-hidden="true" className="file-library-context-preview-tag">{extensionTag}</span> : null}
        </div>
        <div className="file-library-context-entry-heading">
          <div className="min-w-0">
            <h2 id="file-library-context-entry-title" className="break-words text-base font-semibold text-[var(--zc-text-primary)]">{selected.displayName}</h2>
            <p className="mt-1 text-xs text-[var(--zc-text-secondary)]">{typeLabel} · {isDirectory ? t("browseLocalFolder") : t("browseLocalFile")}</p>
          </div>
        </div>
        {actions}
        <dl className="file-library-context-facts">
          {selected.displayPath ? <BrowseFact label={t("fileLibraryContextLocation")} value={friendlyLocation(selected.displayPath)} title={selected.displayPath} /> : null}
          <BrowseFact label={t("fileLibraryContextSize")} value={selected.size === undefined ? "—" : formatBytesCompact(selected.size)} />
          <BrowseFact label={t("fileLibraryContextModified")} value={selected.modifiedAt === undefined ? "—" : formatRelativeDate(String(selected.modifiedAt), projection.language)} />
          {selected.createdAt === undefined ? null : <BrowseFact label={t("fileLibraryContextCreated")} value={formatDateOnly(String(selected.createdAt), projection.language)} />}
          {selected.isHidden ? <BrowseFact label={t("fmHiddenAttribute")} value={t("fmAttributeHidden")} /> : null}
          {nonLocalMaterialization ? <BrowseFact label={t("fileLibraryContextMaterialization")} value={materializationLabel(selected.materialization, t)} /> : null}
          {hasLocationWarning ? <BrowseFact label={t("fileLibraryContextAvailability")} value={availabilityValue} /> : null}
        </dl>
        <details className="file-library-context-more" data-context-more-attributes>
          <summary>{t("fileLibraryContextMoreAttributes")}</summary>
          <dl className="file-library-context-facts is-nested">
            <BrowseFact label={t("fileLibraryContextType")} value={typeLabel} />
            <BrowseFact label={t("fileLibraryContextKind")} value={isDirectory ? t("browseFolder") : t("browseFile")} />
            {selected.displayPath ? <BrowseFact label={t("fileLibraryContextAbsolutePath")} value={selected.displayPath} /> : null}
            <BrowseFact label={t("fmHiddenAttribute")} value={t(selected.isHidden ? "fmAttributeHidden" : "fmAttributeNotHidden")} />
            <BrowseFact label={t("fileLibraryContextMaterialization")} value={materializationLabel(selected.materialization, t)} />
            <BrowseFact label={t("fileLibraryContextAvailability")} value={availabilityValue} />
          </dl>
        </details>
        {isDirectory && projection.onPreview ? <button type="button" className={buttonSecondary} onClick={(event) => projection.onPreview?.(selected, event.currentTarget)}>{t("fmCalculateFolderSize")}</button> : null}
        {!isDirectory ? (
          <BrowsePersonalMarksSection
            entry={selected}
            t={t}
            onOpenPreview={(trigger) => projection.onPreview?.(selected, trigger)}
          />
        ) : null}
      </section>
    );
  }

  const onlyLoadedDetails = projection.selectedEntries.length < projection.selectedCount;
  return (
    <section className="file-library-context-content-inner" aria-labelledby="file-library-context-selection-title">
      <div className="file-library-context-entry-heading">
        <span className="file-library-context-entry-icon" aria-hidden="true"><Info size={18} /></span>
        <div className="min-w-0">
          <h2 id="file-library-context-selection-title" className="text-base font-semibold text-[var(--zc-text-primary)]">{t("fileLibraryContextSelectionTitle")}</h2>
          <p className="mt-1 text-xs text-[var(--zc-text-secondary)]">{projection.locationLabel}</p>
        </div>
      </div>
      {actions}
      <p className="file-library-context-selection-count">{browseSelectedSummaryText(projection)}</p>
      <dl className="file-library-context-facts">
        <BrowseFact label={t("fileLibraryContextSize")} value={browseSizeLabel(projection)} />
        <BrowseFact label={t(onlyLoadedDetails ? "fileLibraryContextLoadedTypes" : "fileLibraryContextTypes")} value={projection.typeCounts.map((item) => `${item.label} ×${item.count}`).join(" · ") || t("browseUnknownValue")} />
      </dl>
      {!onlyLoadedDetails && projection.selectionScope === "loaded" && <BatchTags entries={projection.selectedEntries} t={t} />}
      {projection.selectionScope === "loaded" || onlyLoadedDetails ? (
        <p className="file-library-context-note"><Info size={15} aria-hidden="true" />{t(onlyLoadedDetails ? "fileLibraryContextBrowseLoadedDetails" : "fileLibraryContextBrowseMultiSafety")}</p>
      ) : null}
    </section>
  );
}

/** The prototype's 3D archive glyph (f-zip): an isometric box with a dashed seam. */
function ArchiveGlyph({ size = 46, strokeWidth = 1.25 }: { size?: number; strokeWidth?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M3.6 8.4 12 4l8.4 4.4v7.2L12 20l-8.4-4.4z" />
      <path d="M3.6 8.4 12 12.8l8.4-4.4" />
      <path d="M12 12.8V20" strokeDasharray="2.2 2.2" />
    </svg>
  );
}

/** Inspector location: the parent folder as a readable chain, not the absolute path. */
function friendlyLocation(path: string) {
  const normalized = path.replace(/\\/g, "/");
  const cut = normalized.lastIndexOf("/");
  const parent = cut > 0 ? normalized.slice(0, cut) : normalized;
  const withoutDrive = parent.replace(/^[A-Za-z]:/, "").replace(/^\/+/, "");
  const parts = withoutDrive.split("/").filter(Boolean);
  return parts.length > 0 ? parts.join(" / ") : parent;
}

function BrowseFact({ label, value, title }: { label: string; value: string; title?: string }) {
  return <div><dt>{label}</dt><dd title={title ?? value}>{value}</dd></div>;
}

function browseSizeLabel(projection: BrowseContextProjection) {
  if (projection.size.total === null) return projection.t("fileLibraryContextUnknownSize");
  const formatted = formatBytes(projection.size.total);
  return projection.size.state === "partial"
    ? `${formatted} · ${projection.t("fileLibraryContextPartialSize")}`
    : formatted;
}


function contextTitle(projection: ContextPanelProjection) {
  return projection.source === "library"
    ? projection.inspector.t("fileLibraryContextTitle")
    : projection.t("fileLibraryContextTitle");
}

function contextDescription(projection: ContextPanelProjection) {
  return projection.source === "library"
    ? projection.inspector.t("fileLibraryContextDescription")
    : projection.t("browseInspectorDescription");
}

function contextCloseLabel(projection: ContextPanelProjection) {
  return projection.source === "library"
    ? projection.inspector.t("fileLibraryContextClose")
    : projection.t("fileLibraryContextClose");
}

function SelectedPreviewActions({ projection }: { projection: ContextPanelProjection }) {
  const [index, setIndex] = useState(0);
  const t: Translator = projection.source === "library" ? projection.inspector.t : projection.t;
  const items = projection.source === "library" ? projection.inspector.selectedFiles.slice(0, SELECTED_PREVIEW_LIMIT) : projection.selectedEntries.slice(0, SELECTED_PREVIEW_LIMIT);
  const current = items[Math.min(index, Math.max(0, items.length - 1))];
  if (!current) return null;
  const name = "name" in current ? current.name : current.displayName;
  const showSelectionNavigation = items.length > 1;
  const preview = (position: number, trigger: HTMLButtonElement) => {
    setIndex(position);
    if (projection.source === "library") {
      const file = projection.inspector.selectedFiles[position];
      if (file && !file.isStale) projection.inspector.onPreviewSelection?.(file.id, trigger);
    } else {
      const entry = projection.selectedEntries[position];
      if (entry) projection.onPreview?.(entry, trigger);
    }
  };
  return <section className="file-library-context-actions" aria-label={t("u4SelectionPreview")}>
    {showSelectionNavigation ? <p className="break-words text-xs">{name}{"isStale" in current && current.isStale ? ` · ${t("libraryFileNotFound")}` : ""} · {t("u4SelectionPreview")} {index + 1}/{items.length}</p> : null}
    <div>
      {showSelectionNavigation ? <button className={buttonSecondary} disabled={index === 0} aria-label={t("u4Previous")} onClick={(event) => preview(index - 1, event.currentTarget)}>←</button> : null}
      <button className={buttonSecondary} data-context-action="primary" disabled={"isStale" in current && current.isStale} onClick={(event) => preview(index, event.currentTarget)}>{t("libraryPreview")}</button>
      <button className={buttonSecondary} data-context-action="quiet" disabled={"isStale" in current && current.isStale} onClick={() => {
        if (projection.source === "library") { const file = projection.inspector.selectedFiles[index]; if (file) projection.inspector.onReveal(file.id); }
        else { const entry = projection.selectedEntries[index]; if (entry) projection.onReveal?.(entry); }
      }}>{libraryRevealLabel(t)}</button>
      {showSelectionNavigation ? <button className={buttonSecondary} disabled={index + 1 >= items.length} aria-label={t("u4Next")} onClick={(event) => preview(index + 1, event.currentTarget)}>→</button> : null}
    </div>
  </section>;
}
