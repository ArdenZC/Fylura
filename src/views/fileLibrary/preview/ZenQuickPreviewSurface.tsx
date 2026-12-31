import { PreviewFailureAction, PreviewOpenExternal } from "./PreviewOpenExternal";
import { OfficeToolsSlot, ReaderActionSlot } from "./PreviewReader";
import { usePreviewTurn } from "./usePreviewTurn";
import { AudioTurnFrame } from "./AudioStage";
import { Info, Pin, X } from "lucide-react";
import { previewIcons, previewLayout } from "./previewLayout";
import { useCallback, useEffect, useId, useState, type RefObject } from "react";
import { tauriApi } from "../../../api/tauriApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { useAppStore } from "../../../store/useAppStore";
import { buttonSecondary, cn, overlaySurface } from "../../../utils/tw";
import { usePreviewExperience } from "./PreviewExperienceProvider";
import {
  metadataFromSnapshot,
  previewStateAnnouncement,
  renderPreviewBody,
  usePreviewImagePresentation,
  usePreviewPdfPresentation
} from "./PreviewContent";
import { previewArrowDirection } from "./previewSiblingNavigation";
import { PreviewNavigation } from "./PreviewNavigation";
import { previewPresentationState } from "./previewExperienceController";
import type { MaterializationState, PreviewAssetRequest, PreviewNativePresentation, PreviewSnapshot } from "../../../types/fileWorkspace";
import { materializationLabel } from "../presentation/fileLibraryPresentation";
import { formatBytes, formatDate } from "../../../utils/format";

export function ZenQuickPreviewSurface({
  mode,
  surfaceRef,
  onClose
}: {
  mode: "floating" | "pinned";
  surfaceRef?: RefObject<HTMLElement | null>;
  onClose?: () => void;
}) {
  const { controller, state } = usePreviewExperience();
  const { language, t } = useI18nContext();
  // The floating host is portaled outside the app root, so the root's
  // data-density attribute is not an ancestor here; the card carries its own.
  const density = useAppStore((store) => store.density);
  const titleId = useId();
  const descriptionId = useId();
  const detailsOpen = state.detailsOpen;
  const requestPreviewAsset = useCallback(
    (request: PreviewAssetRequest) => controller.requestPreviewAsset(request),
    [controller]
  );
  const updateNativePreviewGeometry = useCallback(
    (previewId: string, presentation: PreviewNativePresentation) => controller.updateNativePreviewGeometry(previewId, presentation),
    [controller]
  );
  const imagePresentation = usePreviewImagePresentation(state.snapshot, state.source);
  const pdfPresentation = usePreviewPdfPresentation(state.snapshot, state.source);
  const turn = usePreviewTurn(state, imagePresentation.state, pdfPresentation.state);
  const layout = turn.previousLayout ?? previewLayout(state.source);
  const holding = turn.previousTitle !== null;
  const [readerSlot, setReaderSlot] = useState<HTMLSpanElement | null>(null);
  const [officeSlot, setOfficeSlot] = useState<HTMLDivElement | null>(null);
  const presentation = previewPresentationState(state.phase, state.snapshot, imagePresentation.state, pdfPresentation.state);
  const pending = state.visible && (presentation === "resolving" || presentation === "loading");
  const [slowEpoch, setSlowEpoch] = useState<number | null>(null);
  useEffect(() => {
    if (!pending) return;
    const timer = window.setTimeout(() => setSlowEpoch(state.frontendEpoch), 180);
    return () => window.clearTimeout(timer);
  }, [pending, state.frontendEpoch]);
  const deferProgress = pending && slowEpoch !== state.frontendEpoch;

  if (!state.visible || state.host !== mode) return null;

  const source = state.source;
  const metadata = metadataFromSnapshot(state.snapshot);
  const title = source?.displayName ?? (mode === "pinned" ? t("previewPinnedTitle") : t("previewHostTitle"));
  const description = source?.source === "browse" ? t("previewBrowseSource") : t("previewLibrarySource");
  const fileType = metadata?.mediaType ?? source?.typeHint ?? source?.extension;
  const fileSize = metadata?.sizeBytes ?? source?.size;
  const modifiedAt = metadata?.modifiedAtEpochMs ?? source?.modifiedAt;
  const materialization = metadata?.materialization ?? source?.materialization;
  const canReveal = source?.previewSource.kind === "managed" && Boolean(state.snapshot?.effectiveCapabilities.canReveal);
  const { navigation } = state;
  const navigationLabel = navigation === null
    ? fileType ?? title
    : t(navigation.hasMore ? "previewSiblingLoadedPosition" : "previewSiblingPosition")
      .replace("{index}", String(navigation.currentIndex + 1))
      .replace("{count}", String(navigation.loadedCount)) + (fileType ? " · " + fileType : "");
  const closePreview = onClose ?? (() => controller.close("button"));

  async function revealCurrentFile() {
    if (!canReveal || source?.previewSource.kind !== "managed") return;
    await tauriApi.revealFileLibraryEntry(source.previewSource.fileId).catch(() => undefined);
  }

  return (
    <section
      className={cn(overlaySurface, "zc-quick-preview-card")}
      role="dialog"
      aria-modal={mode === "floating" ? "true" : "false"}
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      data-preview-card="true"
      data-density={density}
      data-preview-surface-mode={mode}
      data-preview-size={mode === "floating" ? layout : undefined}
      data-preview-details-open={detailsOpen ? "true" : "false"}
      data-preview-state={state.phase}
      data-preview-content-state={presentation}
      data-preview-defer-progress={deferProgress || undefined}
      data-preview-epoch={state.frontendEpoch}
      data-preview-source={source?.source ?? "none"}
      data-preview-identity={source?.previewSource.kind === "managed"
        ? source.previewSource.fileId
        : source?.previewSource.kind === "ephemeral"
          ? source.previewSource.browseSessionId + ":" + source.previewSource.entryId
          : "none"}
      ref={surfaceRef}
      onKeyDownCapture={event => {
        // Some WebViews report the final IME key only as 229. Let the IME
        // own Enter/Escape before nested tools or the modal process them.
        if ((event.nativeEvent.isComposing || event.keyCode === 229)
          && (event.key === "Enter" || event.key === "Escape")) event.stopPropagation();
      }}
      onKeyDown={(event) => {
        if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229) {
          if (event.key === "Escape") event.stopPropagation();
          return;
        }
        if (event.key === "Escape") {
          const button = readerSlot?.querySelector<HTMLButtonElement>('[aria-expanded="true"]')
            ?? officeSlot?.querySelector<HTMLButtonElement>('[data-office-find][aria-expanded="true"]');
          if (button) {
            event.preventDefault();
            event.stopPropagation();
            button.click();
            button.focus({ preventScroll: true });
            return;
          }
        }
        const direction = previewArrowDirection(event.nativeEvent);
        const canQueue = state.navigationBusy || state.awaitingSibling;
        if (direction && (state.navigation || canQueue)) {
          event.preventDefault();
          event.stopPropagation();
          if (canQueue || (direction === "next" ? state.navigation?.nextAvailable : state.navigation?.previousAvailable)) {
            event.currentTarget.focus({ preventScroll: true });
            turn.capture(direction, navigationLabel);
            void controller.moveSibling(direction).catch(() => false);
          }
          return;
        }
        if (event.altKey || event.shiftKey
          || !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "f") return;
        const tools = event.currentTarget.querySelector<HTMLButtonElement>("[data-office-find], [data-reader-find]");
        if (tools?.getAttribute("aria-expanded") === "false") {
          event.preventDefault();
          event.stopPropagation();
          tools.click();
          return;
        }
        const find = event.currentTarget.querySelector<HTMLInputElement>(".zc-preview-reader-tools input");
        if (!find) return;
        event.preventDefault();
        event.stopPropagation();
        find.focus();
        find.select();
      }}
      tabIndex={-1}
    >
      <QuickPreviewHeader
        setReaderSlot={setReaderSlot}
        setOfficeSlot={setOfficeSlot}
        mode={mode}
        title={turn.previousTitle ?? title}
        typeIcon={previewIcons[layout]}
        navigationLabel={holding ? turn.previousPosition : navigationLabel}
        holding={holding}
        capture={(direction) => turn.capture(direction, navigationLabel)}
        titleId={titleId}
        descriptionId={descriptionId}
        detailsOpen={detailsOpen}
        onDetailsToggle={() => controller.setDetailsOpen(!detailsOpen)}
        onUnpin={() => void controller.unpin()}
        onPin={() => void controller.pin()}
        onClose={closePreview}
        t={t}
      />
      <div
        className="sr-only"
        role="status"
        aria-live="polite"
        aria-busy={deferProgress}
        aria-atomic="true"
        data-preview-state-announcement="true"
      >
        {previewStateAnnouncement(state.phase, t, state.snapshot, imagePresentation.state, pdfPresentation.state)}
      </div>
      <OfficeToolsSlot.Provider value={officeSlot}>
        <ReaderActionSlot.Provider value={readerSlot}>
          <QuickPreviewViewport
            holding={holding}
            frameRef={turn.canvas}
            pageRef={turn.pages}
            frameKind={turn.frameKind}
            audioFrame={turn.audioFrame}
            onVideoSettled={turn.onVideoSettled}
            onDetailsToggle={() => controller.setDetailsOpen(!detailsOpen)}
            detailsOpen={detailsOpen}
            source={source}
            metadata={metadata}
            language={language}
            t={t}
            state={state}
            requestPreviewAsset={requestPreviewAsset}
            updateNativePreviewGeometry={updateNativePreviewGeometry}
            imagePresentation={imagePresentation}
            pdfPresentation={pdfPresentation}
            fileType={fileType}
            fileSize={fileSize}
            modifiedAt={modifiedAt}
            materialization={materialization}
            canReveal={canReveal}
            onReveal={() => void revealCurrentFile()}
          />
        </ReaderActionSlot.Provider>
      </OfficeToolsSlot.Provider>
    </section>
  );
}

function QuickPreviewHeader({
  setReaderSlot,
  setOfficeSlot,
  holding,
  capture,
  mode,
  title,
  typeIcon: TypeIcon,
  navigationLabel,
  titleId,
  descriptionId,
  detailsOpen,
  onDetailsToggle,
  onUnpin,
  onPin,
  onClose,
  t
}: {
  mode: "floating" | "pinned";
  title: string;
  setReaderSlot: (slot: HTMLSpanElement | null) => void;
  setOfficeSlot: (slot: HTMLDivElement | null) => void;
  holding: boolean;
  capture: (direction: "previous" | "next") => void;
  /** File-type glyph for the left-aligned identity block. */
  typeIcon: typeof previewIcons.file;
  navigationLabel: string;
  titleId: string;
  descriptionId: string;
  detailsOpen: boolean;
  onDetailsToggle: () => void;
  onUnpin: () => void;
  onPin: () => void;
  onClose: () => void;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  return (
    <header className="zc-quick-preview-header">
      <div className="zc-quick-preview-identity">
        <span className="zc-quick-preview-identity-icon" aria-hidden="true">
          <TypeIcon size={16} strokeWidth={1.7} />
        </span>
        <div className="zc-quick-preview-header-title min-w-0">
          <h2 id={titleId} className="zc-quick-preview-title" title={title}>{title}</h2>
          <p className="zc-quick-preview-title-meta" title={navigationLabel}>{navigationLabel}</p>
          <p id={descriptionId} className="sr-only">{t("previewFileInfo")}</p>
        </div>
      </div>
      <div className="zc-quick-preview-header-navigation" ref={setOfficeSlot}>
        <PreviewNavigation compact beforeMove={capture} />
      </div>
      <div className="zc-quick-preview-header-actions">
        <span ref={setReaderSlot} className="zc-quick-preview-reader-action" />
        <button
          type="button"
          className="zc-quick-preview-action"
          aria-label={t("previewFileInfo")}
          title={t("previewFileInfo")}
          aria-expanded={detailsOpen}
          aria-controls="quick-preview-details"
          disabled={holding}
          data-preview-details-toggle="true"
          onClick={onDetailsToggle}
        >
          <Info size={15} aria-hidden="true" />
          <span className="sr-only">{t("previewFileInfo")}</span>
        </button>
        <button
          type="button"
          className="zc-quick-preview-action"
          aria-label={mode === "pinned" ? t("previewUnpin") : t("previewPin")}
          title={mode === "pinned" ? t("previewUnpin") : t("previewPin")}
          aria-pressed={mode === "pinned"}
          disabled={holding}
          data-preview-pin="true"
          data-preview-pin-state={mode}
          onClick={mode === "pinned" ? onUnpin : onPin}
        >
          <Pin size={15} aria-hidden="true" />
          <span className="sr-only">{mode === "pinned" ? t("previewUnpin") : t("previewPin")}</span>
        </button>
        <button
          type="button"
          className="zc-quick-preview-close"
          aria-label={t("libraryPreviewClose")}
          title={t("libraryPreviewClose")}
          onClick={onClose}
        >
          <X size={17} aria-hidden="true" />
        </button>
      </div>
    </header>
  );
}

function QuickPreviewViewport({
  holding,
  frameRef,
  pageRef,
  frameKind,
  audioFrame,
  onVideoSettled,
  onDetailsToggle,
  detailsOpen,
  source,
  metadata,
  language,
  t,
  state,
  requestPreviewAsset,
  updateNativePreviewGeometry,
  imagePresentation,
  pdfPresentation,
  fileType,
  fileSize,
  modifiedAt,
  materialization,
  canReveal,
  onReveal
}: {
  holding: boolean;
  frameRef: RefObject<HTMLCanvasElement | null>;
  pageRef: RefObject<HTMLDivElement | null>;
  frameKind: ReturnType<typeof usePreviewTurn>["frameKind"];
  audioFrame: ReturnType<typeof usePreviewTurn>["audioFrame"];
  onVideoSettled?: () => void;
  detailsOpen: boolean;
  onDetailsToggle: () => void;
  source: ReturnType<typeof usePreviewExperience>["state"]["source"];
  metadata: ReturnType<typeof metadataFromSnapshot>;
  language: Parameters<typeof formatDate>[1];
  t: ReturnType<typeof useI18nContext>["t"];
  state: ReturnType<typeof usePreviewExperience>["state"];
  requestPreviewAsset: (request: PreviewAssetRequest) => Promise<import("../../../types/fileWorkspace").PreviewAssetArtifact>;
  updateNativePreviewGeometry: (previewId: string, presentation: PreviewNativePresentation) => Promise<PreviewSnapshot | null>;
  imagePresentation: ReturnType<typeof usePreviewImagePresentation>;
  pdfPresentation: ReturnType<typeof usePreviewPdfPresentation>;
  fileType: string | undefined;
  fileSize: number | undefined;
  modifiedAt: number | undefined;
  materialization: MaterializationState | undefined;
  canReveal: boolean;
  onReveal: () => void;
}) {
  return (
    <div
      className="zc-quick-preview-body"
      data-preview-content="true"
      data-preview-details-open={detailsOpen ? "true" : "false"}
    >
      <div
        key={state.frontendEpoch}
        className="zc-quick-preview-content"
        aria-hidden={holding || undefined}
        inert={holding || undefined}
        data-preview-content-mode={state.phase === "content"
          ? state.snapshot?.representation?.representation.family ?? "state"
          : "state"}
      >
        <PreviewFailureAction.Provider value={<PreviewOpenExternal state={state} />}>
          {renderPreviewBody(
            state.phase,
            source,
            metadata,
            language,
            t,
            state.snapshot,
            requestPreviewAsset,
            updateNativePreviewGeometry,
            imagePresentation.publish,
            pdfPresentation.publish,
            {
              icon: previewTypeIcon(source?.extension, fileType, source?.entryKind),
              action: (
                <button type="button" className={buttonSecondary}
                  aria-expanded={detailsOpen} aria-controls={detailsOpen ? "quick-preview-details" : undefined}
                  onClick={onDetailsToggle} data-preview-fallback-details="true">
                  <Info size={15} aria-hidden="true" />
                  {detailsOpen ? t("previewHideDetails") : t("previewShowDetails")}
                </button>
              )
            },
            onVideoSettled
          )}
        </PreviewFailureAction.Provider>
      </div>
      <div ref={pageRef} inert className="zc-preview-turn-frame" aria-hidden="true" hidden={frameKind !== "pages"} />
      {audioFrame && <AudioTurnFrame frame={audioFrame} />}
      <canvas ref={frameRef} className="zc-preview-turn-frame" aria-hidden="true"
        data-video-frame={frameKind === "video" || undefined} hidden={frameKind !== "video" && frameKind !== "bitmap"} />
      {detailsOpen ? (
        <aside id="quick-preview-details" className="zc-quick-preview-inspector" aria-label={t("previewFileInfo")}>
          <h3>{t("previewFileInfo")}</h3>
          <dl data-preview-details-facts="true">
            {fileType ? <PreviewFact label={t("previewFileType")} value={fileType} /> : null}
            {fileSize === undefined ? null : <PreviewFact label={t("previewFileSize")} value={formatBytes(fileSize)} />}
            {modifiedAt === undefined ? null : <PreviewFact label={t("previewFileModified")} value={formatDate(String(modifiedAt), language)} />}
            {materialization ? <PreviewFact label={t("previewMaterializationLabel")} value={materializationLabel(materialization, t)} /> : null}
          </dl>
          {canReveal ? (
            <div className="zc-quick-preview-details-actions">
              <button type="button" className={buttonSecondary} onClick={onReveal} data-preview-reveal="true">
                {t("previewShowLocation")}
              </button>
            </div>
          ) : null}
        </aside>
      ) : null}
    </div>
  );
}

function PreviewFact({ label, value }: { label: string; value: string }) {
  return <div className="zc-quick-preview-fact"><dt>{label}</dt><dd title={value}>{value}</dd></div>;
}

/**
 * Type glyph for the preview identity block. Presentation only: the preview
 * source still comes from the controller's opaque projection.
 */
export function previewTypeIcon(
  extension: string | undefined,
  mediaType: string | undefined,
  entryKind: "file" | "directory" | undefined
) {
  return previewIcons[previewLayout({ extension, typeHint: mediaType, entryKind: entryKind ?? "file", displayName: "" })];
}
