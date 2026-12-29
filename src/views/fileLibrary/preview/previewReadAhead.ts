import { preloadPreviewNeighbor } from "../../../api/fileWorkspaceApi";
import type { PreviewExperienceState } from "./previewExperienceController";
import type { PreviewSiblingDirection, PreviewSiblingNavigationProjection } from "./previewSiblingNavigation";
import type { PreviewSourceProjection } from "./previewSource";

// Ordinary Browse rows report "unknown" until the backend checks the file.
// Only reject definite negative hints here. A hint never grants a read.
function candidate(file: PreviewSourceProjection) {
  return file.entryKind === "file" && file.size !== 0 && !file.displayName.startsWith(".")
    && (!file.materialization || file.materialization === "unknown"
      || file.materialization === "local" || file.materialization === "boundary_readable");
}

/** Warm at most one already-loaded sibling after navigation has settled.
 * Never move the cursor or start a hidden preview. The backend checks both
 * opaque sources, the active request and volume before reading any bytes. */
export class PreviewReadAhead {
  direction: PreviewSiblingDirection = "next";
  private timer?: ReturnType<typeof setTimeout>;
  private requestedEpoch = -1;
  private activeEpoch = -1;

  update(state: PreviewExperienceState, siblings: PreviewSiblingNavigationProjection | null) {
    clearTimeout(this.timer);
    this.timer = undefined;
    const navigating = state.navigationBusy || state.awaitingSibling;
    this.activeEpoch = state.visible && !navigating ? state.frontendEpoch : -1;
    const { source, snapshot, navigation, frontendEpoch } = state;
    if (!state.visible || navigating || state.phase !== "content" || state.detailsOpen
      || this.requestedEpoch === frontendEpoch || !navigation || !siblings?.neighbor
      || !source || !candidate(source) || snapshot?.state !== "ready"
      || snapshot.previewId !== state.previewId || !snapshot.sourceVersion) return;

    const { previewId, requestId, sourceVersion } = snapshot;
    const { currentIndex, loadedCount } = navigation;
    if (loadedCount < 2 || (currentIndex === loadedCount - 1 && navigation.hasMore && this.direction === "next")) return;
    const direction = currentIndex === 0 ? "next" : currentIndex === loadedCount - 1 ? "previous" : this.direction;
    const lookup = siblings.neighbor;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      const next = lookup(direction);
      if (!next || !candidate(next) || next.source !== source.source || next.key === source.key
        || next.generation !== source.generation) return;
      this.requestedEpoch = frontendEpoch;
      void preloadPreviewNeighbor({ previewId, requestId, sourceVersion, source: next.previewSource })
        .then((eligible) => {
          if (eligible && this.activeEpoch === frontendEpoch && next.extension?.toLowerCase() === "pdf") {
            // Load the viewer module only. Opening the document still requires
            // its own fresh request, version and range authorization.
            return import("./renderers/pdfRangeTransport");
          }
        })
        .catch(() => undefined);
    }, 320);
  }
}
