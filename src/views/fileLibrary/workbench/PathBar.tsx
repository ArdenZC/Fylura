import {
  ArrowLeft,
  ArrowRight,
  Check,
  Pencil,
  FolderOpen,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  useChromeContext,
  useI18nContext,
} from "../../../contexts/AppContexts";
import { fileManagementApi, type SavedPlace } from "../../../api/fileManagementApi";
import { useFileLibraryExperience } from "../FileLibraryExperienceProvider";
import { admittedBrowseTarget } from "../fileLibraryExperience";
import { isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { historySwipe } from "./trackpad";
import { usePane } from "./PaneContext";
import { displayPathWithoutNamespace, readableError } from "../../../utils/viewHelpers";
import { isBrowserMockEnabled } from "../../../utils/runtimeMode";
import { currentWorkbenchBrowsePath, workbenchTargetKey } from "./workbenchModel";
import { browsePathCrumbs, fileLibraryPathPlatform } from "../pathSemantics";

export function pathCrumbs(path: string, platform?: string) {
  const inferredPlatform = platform ?? (/^(?:[A-Za-z]:[\\/]|[\\/]{2})/.test(path) ? "win32" : "darwin");
  return browsePathCrumbs(path, fileLibraryPathPlatform(inferredPlatform));
}

export interface PanePlaces {
  sessionId: string;
  pathRefId: string;
  entries: SavedPlace[];
}

// A wide workbench mounts the shared path bar only for the focused pane.
// Resolve each visible pane's destination here so switching focus cannot
// discard a pending Places response for a different pane.
export function usePaneLocation() {
  const pane = usePane();
  const { controller, state } = useFileLibraryExperience();
  const [error, setError] = useState("");
  const [places, setPlaces] = useState<PanePlaces | null>(null);
  const visible = pane?.visible ?? true;
  const updateLocation = pane?.updateLocation;
  const target = admittedBrowseTarget(state.workspace);
  const targetKey = workbenchTargetKey(target);
  useEffect(() => {
    if (!visible || !updateLocation) return;
    if (pane?.pathTargetKey !== targetKey) updateLocation("", targetKey);
    setError("");
    if (target?.kind !== "browse" || target.location.kind !== "ephemeral") {
      setPlaces(null);
      return;
    }
    const sessionId = target.location.browseSessionId;
    const pathRefId = target.pathRef.id;
    let cancelled = false;
    const isCurrent = () => !cancelled &&
      workbenchTargetKey(admittedBrowseTarget(controller.getState().workspace)) === targetKey;
    void fileManagementApi.fileLibraryPlaces({
      sessionId,
      pathRef: target.pathRef,
    }).then((places) => {
      if (!isCurrent()) return;
      setPlaces({ sessionId, pathRefId, entries: places });
      updateLocation(places.find((place) => place.current)?.routingHint ?? "", targetKey);
    }).catch((cause) => {
      if (isCurrent()) {
        setPlaces(null);
        setError(readableError(cause));
      }
    });
    return () => { cancelled = true; };
  }, [controller, visible, targetKey, updateLocation]);
  const current = target?.location.kind === "ephemeral" && places?.sessionId === target.location.browseSessionId
    && places.pathRefId === target.pathRef.id ? places : null;
  // The admitted root is usable while Places checks recent locations. Its
  // own restore locator is a navigation hint only. Never publish it as a
  // resolved pane path, or use it for a child, a released session or a write.
  let navigationHint = currentWorkbenchBrowsePath(pane?.routingHint ?? "", pane?.pathTargetKey, target);
  if (!navigationHint && target?.location.kind === "ephemeral" && target.pathRef.id === state.workspace.browse?.rootPathRef.id
    && workbenchTargetKey(controller.workspace.session.currentTarget) === targetKey) {
    const locator = controller.workspace.session.serializeRestoreLocator();
    if (locator?.kind === "browse") navigationHint = locator.routingHint;
  }
  const routingHint = state.detachedBrowse ? "" : state.mode === "browse" ? navigationHint ?? "" : pane?.routingHint ?? "";
  return { error, places: current, routingHint };
}

export function PathBar({ locationError, routingHint }: { locationError: string; routingHint: string }) {
  const pane = usePane();
  const { controller, state } = useFileLibraryExperience();
  const { platform } = useChromeContext();
  const { t } = useI18nContext();
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const input = useRef<HTMLInputElement | null>(null);
  const editor = useRef<HTMLFormElement>(null);
  const editButton = useRef<HTMLButtonElement>(null);
  const restoreEditFocus = useRef(false);
  const swipe = useRef(historySwipe());
  const cancelEditing = () => {
    restoreEditFocus.current = true;
    setEditing(false);
  };
  useEffect(() => {
    if (!editing) return;
    const outside = (event: Event) => {
      if (event.target instanceof Node && !editor.current?.contains(event.target)) setEditing(false);
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside, true);
    };
  }, [editing]);
  useEffect(() => { setEditing(false); }, [pane?.id, pane?.focused, state.detachedBrowse]);
  const visibleRef = useRef(pane?.visible ?? true);
  visibleRef.current = pane?.visible ?? true;
  useEffect(() => {
    visibleRef.current = pane?.visible ?? true;
    return () => { visibleRef.current = false; };
  }, []);
  const target = state.workspace.session.currentTarget;
  const activePath = platform === "win32" ? displayPathWithoutNamespace(routingHint) : routingHint;
  const canGoBack = state.workspace.session.historyIndex > 0 || (state.detachedBrowse && target !== null);
  const targetKey = workbenchTargetKey(target);
  useEffect(() => { setError(""); }, [targetKey]);
  useEffect(() => {
    if (!editing && restoreEditFocus.current) {
      restoreEditFocus.current = false;
      editButton.current?.focus({ preventScroll: true });
    }
    if (editing && !busy) {
      input.current?.focus();
      input.current?.select();
    }
  }, [editing, busy]);
  useEffect(() => {
    if (!pane?.focused || !pane.visible) return;
    const shortcut = (event: globalThis.KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.isComposing || event.keyCode === 229 || event.shiftKey || event.repeat ||
        document.querySelector('[aria-modal="true"]')
      )
        return;
      const historyKeys = platform === "darwin"
        ? event.metaKey && !event.altKey && !event.ctrlKey && (event.key === "[" || event.key === "]")
        : event.altKey && !event.ctrlKey && !event.metaKey && (event.key === "ArrowLeft" || event.key === "ArrowRight");
      if (historyKeys && !isFileLibraryShortcutExcludedTarget(event.target)) {
        event.preventDefault();
        void navigateHistory(event.key === "ArrowLeft" || event.key === "[" ? "back" : "forward");
        return;
      }
      if (
        event.altKey ||
        !(event.ctrlKey || event.metaKey) ||
        event.key.toLowerCase() !== "l"
      )
        return;
      event.preventDefault();
      setValue(activePath);
      setEditing(true);
      requestAnimationFrame(() => {
        input.current?.focus();
        input.current?.select();
      });
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [pane?.focused, pane?.visible, activePath, platform, busy, controller]);
  useEffect(() => {
    const root = pane?.rootRef.current;
    if (platform !== "darwin" || !root || !pane?.focused || !pane.visible) return;
    const wheel = (event: WheelEvent) => {
      const list = event.target instanceof Element
        ? event.target.closest<HTMLElement>("[data-browse-list], [data-browse-grid]") : null;
      const direction = swipe.current(event, !!list && !busy && !editing && !event.ctrlKey &&
        list.scrollWidth <= list.clientWidth && !isFileLibraryShortcutExcludedTarget(event.target) &&
        !document.querySelector('[aria-modal="true"]'));
      if (!direction) return;
      if (direction === "back" ? !canGoBack :
          state.workspace.session.historyIndex >= state.workspace.session.history.length - 1) return;
      void navigateHistory(direction);
    };
    root.addEventListener("wheel", wheel, { passive: true });
    return () => root.removeEventListener("wheel", wheel);
  }, [platform, pane?.rootRef, pane?.focused, pane?.visible, busy, editing, canGoBack, state.workspace.session, controller]);

  async function navigate(path: string) {
    if (busy || !path.trim()) return;
    if (path === activePath && target?.kind === "browse" && !locationError) {
      setEditing(false);
      return;
    }
    setBusy(true);
    setError("");
    try {
      const mockMode = isBrowserMockEnabled();
      if (platform !== "win32" && platform !== "darwin" && !mockMode)
        throw Error(t("wbPlatformUnavailable"));
      const admitted = await controller.openBrowse(
        {
          platform: platform === "darwin" ? "macos" : "windows",
          routingHint: path.trim(),
          displayHint: path.trim(),
        },
        () => visibleRef.current,
      );
      if (!admitted) throw Error(t("wbNavigationFailed"));
      setEditing(false);
      void controller.workspace.releaseReadmittableHistorySessions();
    } catch (cause) {
      setError(readableError(cause));
    } finally {
      setBusy(false);
    }
  }
  async function navigateHistory(direction: "back" | "forward") {
    if (busy) return;
    setError("");
    setBusy(true);
    try {
      await controller[direction]();
      void controller.workspace.releaseReadmittableHistorySessions();
    } catch (cause) {
      setError(readableError(cause));
    } finally {
      setBusy(false);
    }
  }
  // Breadcrumbs arrive through a React portal. Listen on their DOM host so
  // current-folder clicks and blank-space clicks use the same editor.
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const node = bar.current;
    if (!node || editing || busy || state.mode !== "browse") return;
    const begin = (event: MouseEvent) => {
      if (!(event.target instanceof Element) || event.target.closest("button:not([aria-current]), input, select, form, a")) return;
      setValue(activePath);
      setEditing(true);
    };
    // Read aria-current before the portal navigates. By the bubble phase
    // React can have reused the clicked ancestor as the current folder.
    node.addEventListener("click", begin, true);
    return () => node.removeEventListener("click", begin, true);
  }, [activePath, editing, busy, state.mode]);
  const edit = () => {
    setValue(activePath);
    setEditing(true);
  };
  return (
    <div className="wb-path-section">
      <div
        className="wb-pathbar"
        aria-label={t("wbPathNavigation")}
        title={!editing && activePath ? activePath : undefined}
        ref={bar}
      >
        <button
          type="button"
          className="wb-icon"
          title={t("fileLibraryBack")}
          aria-label={t("fileLibraryBack")}
          disabled={busy || !canGoBack}
          onClick={() => void navigateHistory("back")}
        >
          <ArrowLeft size={15} />
        </button>
        <button
          type="button"
          className="wb-icon"
          title={t("fileLibraryForward")}
          aria-label={t("fileLibraryForward")}
          disabled={
            busy ||
            state.workspace.session.historyIndex >=
              state.workspace.session.history.length - 1
          }
          onClick={() => void navigateHistory("forward")}
        >
          <ArrowRight size={15} />
        </button>
        {pane && <div id={`wb-crumbs-${pane.id}`} className="wb-crumbs" hidden={editing || state.mode !== "browse" || state.detachedBrowse} />}
        {!editing && !activePath && (state.detachedBrowse || target?.kind !== "browse") && (
          <span className="wb-crumbs-empty">{t(state.detachedBrowse ? "navStart" : "fileLibraryNoFolderOpen")}</span>
        )}
        {editing ? (
          <form
            ref={editor}
            className="wb-path-edit"
            onSubmit={(event) => {
              event.preventDefault();
              void navigate(value);
            }}
          >
            <input
              ref={input}
              aria-label={t("wbPathInput")}
              value={value}
              disabled={busy}
              placeholder={t("fmPathHint")}
              onChange={(event) => setValue(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape" && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  event.stopPropagation();
                  cancelEditing();
                }
              }}
            />
            <button
              className="wb-icon"
              aria-label={t("fmGo")}
              disabled={busy || !value.trim()}
            >
              <Check size={15} />
            </button>
            <button
              type="button"
              className="wb-icon"
              aria-label={t("fmCancel")}
              disabled={busy}
              onClick={cancelEditing}
            >
              <X size={15} />
            </button>
          </form>
        ) : (
          <>
            <nav className="wb-crumbs" hidden={!!pane && state.mode === "browse"} aria-label={t("browseBreadcrumbLabel")}>
              <FolderOpen size={14} />
              {routingHint ? (
                pathCrumbs(routingHint, platform).map((crumb, index, crumbs) => (
                  <button
                    key={crumb.path}
                    title={displayPathWithoutNamespace(crumb.path)}
                    aria-current={
                      index === crumbs.length - 1 ? "page" : undefined
                    }
                    onClick={() =>
                      index === crumbs.length - 1
                        ? edit()
                        : void navigate(crumb.path)
                    }
                  >
                    {crumb.label}
                  </button>
                ))
              ) : (
                <button onClick={edit}>
                  {t(
                    state.mode === "library"
                      ? "fileLibraryModeLibrary"
                      : "wbEnterPath",
                  )}
                </button>
              )}
            </nav>
            <button
              className="wb-icon"
              ref={editButton}
              aria-label={t("wbEditPath")}
              title={`${t("wbEditPath")} (${platform === "darwin" ? "⌘L" : "Ctrl+L"})`}
              onClick={edit}
            >
              <Pencil size={14} />
            </button>
          </>
        )}
      </div>
      {(error || locationError) && (
        <p className="wb-path-error" role="alert">
          {error || locationError}
        </p>
      )}
    </div>
  );
}
