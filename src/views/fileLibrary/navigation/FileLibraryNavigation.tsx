import { useFileManagementStore } from "../management/fileManagementStore";
import { useScrollActivity } from "../useScrollActivity";
import { MarkCollection } from "../context/MarkCollection";
import { networkAvailabilityFromBrowseError } from "./mountedLocations";
import { MountedVolumeList } from "./MountedVolumeList";
import { useBrowsePlaces } from "../browse/useBrowsePlaces";
import { workspacePlatformForRuntime } from "../browse/browseSourceOwner";
import { usePaneQuerySelector, usePane } from "../workbench/PaneContext";
import {
  Bookmark,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  Clock3,
  Cloud,
  Download,
  FileText,
  Filter,
  Folder,
  HardDrive,
  Home,
  Layers3,
  MapPin,
  Monitor,
  Network,
  Package,
  RotateCw,
  Shapes,
  Sparkles,
  Star,
  Tag,
  type LucideIcon
} from "lucide-react";
import {
  countBrowseMarksByTag,
  countStarredOrNotedBrowseMarks,
  getAllBrowseTags,
  resolveBrowseTagLabel,
  useBrowsePersonalMarksSnapshot
} from "../context/browsePersonalMarksStore";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Translator } from "../../../types/ui";
import type { KnownLocation } from "../../../api/fileManagementApi";
import type { LocationDescriptor, LocationKind } from "../../../types/fileWorkspace";

import { detectBrowserPlatform, displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import type { FileLibraryExperienceController, FileLibraryExperienceState } from "../fileLibraryExperience";
import { isActivatableLocation, locationAvailabilityLabel } from "../browse/browseSourceOwner";
import { SideSheet } from "../../shared/ui";
import {
  useLibraryNavigationSurface,
  type LibraryNavigationEntry
} from "../library/libraryNavigationSurface";
import {
  projectLocationGroups,
  type LocationPresentationGroupId,
  type LocationPresentationPlatform
} from "./locationPresentation";
import { DirectoryTree, describeDirectoryTreeError } from "./DirectoryTree";
import { cn } from "../../../utils/tw";
import { currentWorkbenchBrowsePath, workbenchTargetKey } from "../workbench/workbenchModel";
import { fileLibraryPathPlatform, sameFileLibraryPath } from "../pathSemantics";

export type FileLibraryNavigationLayout = "large" | "drawer";

const LOCATION_GROUP_ORDER: readonly LocationKind[] = ["local", "external", "network", "cloud_provider", "unknown"];
const WINDOWS_QUICK_ACCESS = [
  { key: "system:desktop", Icon: Monitor },
  { key: "system:downloads", Icon: Download },
  { key: "system:documents", Icon: Folder }
] as const;

export function groupBrowseLocations(locations: readonly LocationDescriptor[]) {
  const groups = new Map<LocationKind, LocationDescriptor[]>();
  for (const kind of LOCATION_GROUP_ORDER) groups.set(kind, []);
  for (const location of locations) groups.get(location.kind)?.push(location);
  return LOCATION_GROUP_ORDER
    .map((kind) => ({ kind, locations: groups.get(kind) ?? [] }))
    .filter((group) => group.locations.length > 0);
}

export function locationIdentity(location: LocationDescriptor) {
  return location.ref.kind === "managed"
    ? `managed:${location.ref.scanRootId}`
    : `ephemeral:${location.ref.browseSessionId}:${location.ref.locationId}`;
}

export function isLocationNavigationActivatable(
  location: LocationDescriptor,
  mode: "library" | "browse"
) {
  return mode === "library"
    ? location.ref.kind === "managed"
    : isActivatableLocation(location);
}

export function FileLibraryNavigation({
  controller,
  state,
  layout,
  platform = detectBrowserPlatform(),
  t,
  onClose
}: {
  controller: FileLibraryExperienceController;
  state: FileLibraryExperienceState;
  layout: FileLibraryNavigationLayout;
  platform?: LocationPresentationPlatform;
  t: Translator;
  onClose: () => void;
}) {
  const pane = usePane();
  useBrowsePersonalMarksSnapshot();
  const [collapsedSections, setCollapsedSections] = useState<Record<string, boolean>>(() => ({
    recent: true,
    smart: true,
    tags: true,
    external: platform !== "darwin",
    managedLocations: true
  }));
  const [collection, setCollection] = useState<{ tag: string; trigger: HTMLElement }>();
  const toggleSection = useCallback((id: string) => {
    setCollapsedSections((prev) => ({ ...prev, [id]: !prev[id] }));
  }, []);
  const isSectionOpen = (id: string) => !collapsedSections[id];
  const tagCounts = countBrowseMarksByTag();
  const starredOrNotedCount = countStarredOrNotedBrowseMarks();
  const allBrowseTags = getAllBrowseTags();
  const paneId = pane?.id;
  const activeFilter = useFileManagementStore(store => {
    if (state.mode !== "browse" || state.detachedBrowse) return undefined;
    return (paneId ? store.surfaces[paneId]?.read() : store.surface?.())?.browseSource?.queryText;
  });
  function applySmartFilter(text: string) {
    const store = useFileManagementStore.getState();
    const owner = (paneId ? store.surfaces[paneId]?.read() : store.surface?.())?.browseSource;
    const current = controller.getState();
    const target = current.workspace.session.currentTarget;
    if (!owner || current.mode !== "browse" || current.detachedBrowse || target?.kind !== "browse"
      || owner.sessionId !== current.workspace.browse?.sessionId || owner.currentPathRef?.id !== target.pathRef.id
      || workbenchTargetKey(target) !== currentTargetKey) return;
    owner.setQueryText(text === owner.queryText ? "" : text);
  }
  const [locationsLoading, setLocationsLoading] = useState(false);
  const [locationsFailed, setLocationsFailed] = useState(false);
  const [treeNavigationError, setTreeNavigationError] = useState<unknown | null>(null);
  const locationLoadStartedRef = useRef(!!state.workspace.locationsLoaded);
  const locations = state.workspace.locations;
  const librarySurface = useLibraryNavigationSurface();
  const managedLocationEntries = librarySurface?.managedLocations ?? [];
  const managedLocationByIdentity = useMemo(() => new Map(
    managedLocationEntries.map((entry) => [locationIdentity(entry.location), entry])
  ), [managedLocationEntries]);
  const visibleLocations = state.mode === "library"
    ? managedLocationEntries.map((entry) => entry.location)
    : locations;
  const locationGroups = useMemo(
    () => projectLocationGroups(visibleLocations, platform),
    [platform, visibleLocations]
  );

  useEffect(() => {
    if (state.workspace.suspended || pane?.visible === false || locations.length > 0 || locationLoadStartedRef.current) return;
    let cancelled = false;
    locationLoadStartedRef.current = true;
    setLocationsLoading(true);
    setLocationsFailed(false);
    void controller.workspace.loadLocations()
      .then((loaded) => {
        if (cancelled) return;
        setLocationsFailed(loaded === null);
      })
      .catch(() => {
        if (!cancelled) setLocationsFailed(true);
      })
      .finally(() => {
        if (!cancelled) setLocationsLoading(false);
      });
    return () => { cancelled = true; };
  }, [controller.workspace, locations.length, pane?.visible, state.workspace.suspended]);

  const query = usePaneQuerySelector();
  const currentTarget = state.workspace.session.currentTarget;
  const currentTargetKey = workbenchTargetKey(currentTarget);
  const browseTarget = currentTarget?.kind === "browse" ? currentTarget : null;
  const browse = state.workspace.browse;
  const treeAdmissionMatchesTarget = browseTarget?.location.kind === "ephemeral"
    && browse !== null
    && browseTarget.location.browseSessionId === browse.sessionId
    && browse.location.ref.kind === "ephemeral"
    && browse.location.ref.browseSessionId === browse.sessionId
    && browseTarget.location.locationId === browse.location.ref.locationId;
  const treeLocation = state.mode === "browse" && !state.detachedBrowse && treeAdmissionMatchesTarget
    ? browse?.location ?? null
    : null;
  const treeCurrentPath = pane && browseTarget !== null
    ? currentWorkbenchBrowsePath(pane.routingHint, pane.pathTargetKey, browseTarget)
    : null;
  const treeRootPath = treeCurrentPath !== null
    && browse !== null
    && treeAdmissionMatchesTarget
    && browseTarget !== null
    && browseTarget.location.kind === "ephemeral"
    && browseTarget.pathRef.id === browse.rootPathRef.id
    ? treeCurrentPath
    : null;
  useEffect(() => {
    setTreeNavigationError(null);
  }, [currentTargetKey, pane?.routingHint, treeLocation?.ref]);
  /* 收藏 / 最近位置：与原型的两个分组对应，没有数据时不渲染 */
  const openPlace = useCallback(async (path: string, displayName: string) => {
    const runtimePlatform = workspacePlatformForRuntime(platform);
    if (!runtimePlatform) return false;
    const response = await controller.openBrowse({ platform: runtimePlatform, routingHint: path, displayHint: displayName });
    if (!response) return false;
    pane?.updateLocation(path, workbenchTargetKey(controller.getState().workspace.session.currentTarget));
    if (layout === "drawer") onClose();
    return true;
  }, [controller, layout, onClose, pane, platform]);

  const places = useBrowsePlaces({ enabled: state.mode === "browse" && (pane?.visible ?? true), openPath: openPlace, t });
  const { mounted } = places;

  /* 本机卷 → 此电脑；可移动 / 网络 / 云 → 外部设备（原型的分法） */
  const localVolumes = useMemo(
    () => mounted.locations.filter((location) => location.volume?.kind !== "removable"
      && location.volume?.kind !== "network"
      && location.volume?.kind !== "cloud_provider"),
    [mounted.locations]
  );
  const externalVolumes = useMemo(
    () => mounted.locations.filter((location) => location.volume?.kind === "removable"
      || location.volume?.kind === "network"
      || location.volume?.kind === "cloud_provider"),
    [mounted.locations]
  );

  const windowsQuickAccess = platform === "win32" ? WINDOWS_QUICK_ACCESS.flatMap(({ key, Icon }) => {
    const entry = places.entries.find((place) => place.key === key);
    return entry ? [{ entry, Icon }] : [];
  }) : [];
  const macQuickFavorites = platform === "darwin" ? ([
    { key: "system:desktop", Icon: Monitor },
    { key: "system:documents", Icon: Folder },
    { key: "system:downloads", Icon: Download }
  ] as const).flatMap(({ key, Icon }) => {
    const entry = places.entries.find((place) => place.key === key);
    return entry ? [{ entry, Icon }] : [];
  }) : [];
  const favoritePlaces = places.entries.filter((entry) => entry.kind === "favorite");
  const recentPlaces = places.entries.filter((entry) => entry.kind === "recent");
  const comparisonPlatform = fileLibraryPathPlatform(platform);
  const isPlaceActive = (targetPath?: string) => {
    if (state.detachedBrowse || !targetPath || !treeCurrentPath) return false;
    const display = (path: string) => comparisonPlatform === "windows" ? displayPathWithoutNamespace(path) : path;
    return sameFileLibraryPath(display(targetPath), display(treeCurrentPath), comparisonPlatform);
  };

  const openVolume = useCallback((location: KnownLocation) => {
    const runtimePlatform = workspacePlatformForRuntime(platform);
    if (!runtimePlatform) return;
    setTreeNavigationError(null);
    void controller.openBrowse({ platform: runtimePlatform, routingHint: location.path, displayHint: location.displayName }).then((response) => {
      if (!response) throw Error("browse_directory_unavailable");
      if (location.volume?.kind === "network") {
        mounted.recordNetworkBrowse(location.id, location.path, "connected_unverified", response.sessionId);
      }
      pane?.updateLocation(location.path, workbenchTargetKey(controller.getState().workspace.session.currentTarget));
      if (layout === "drawer") onClose();
    }).catch((error) => {
      if (location.volume?.kind === "network") {
        const availability = networkAvailabilityFromBrowseError(error);
        if (availability !== null) mounted.recordNetworkBrowse(location.id, location.path, availability);
      }
      setTreeNavigationError(error);
    });
  }, [controller, layout, mounted, onClose, pane, platform]);
  const locationsLabel = platform === "darwin"
    ? t("fileLibraryNavigationLocationsMac")
    : state.mode === "library" ? t("fileLibraryNavigationLibraryLocations") : t("fileLibraryNavigationLocations");
  const onScroll = useScrollActivity();
  const navigation = (
    <nav
      className="file-library-navigation-panel"
      aria-label={t("fileLibraryNavigationLabel")}
      onScroll={onScroll}
      data-file-library-navigation-panel="true"
      data-file-library-navigation-mode={layout}
    >
      {layout === "large" ? <header className="file-library-navigation-header">
        <div className="min-w-0">
          <h2 className="file-library-navigation-title">{t("fileLibraryNavigationTitle")}</h2>
          <p className="file-library-navigation-description">{t("fileLibraryNavigationDescription")}</p>
        </div>
      </header> : null}

      {/* 起始页：Windows 保留切回起始视图入口；macOS 访达侧栏无起始页 */}
      {state.mode === "browse" && platform !== "darwin" ? <section className="file-library-navigation-section" data-nav-sec="start" aria-label={t("navStart")}>
        <div className="file-library-navigation-list">
          <button
            type="button"
            className={cn("file-library-navigation-item", (state.detachedBrowse || state.workspace.session.currentTarget === null) && "is-active")}
            aria-current={state.detachedBrowse || state.workspace.session.currentTarget === null ? "page" : undefined}
            data-file-library-start="true"
            onClick={() => { controller.returnToStartPage(); if (layout === "drawer") onClose(); }}
          >
            <Home size={16} aria-hidden="true" /><span>{t("navStart")}</span>
          </button>
        </div>
      </section> : null}

      {state.mode === "library" ? <section className="file-library-navigation-section" aria-labelledby="file-library-navigation-library-heading">
        <h3 id="file-library-navigation-library-heading" className="file-library-navigation-section-title">{t("fileLibraryNavigationLibrary")}</h3>
        <div className="file-library-navigation-list">
          {librarySurface ? <>
            <LibraryNavigationButton item={librarySurface.all} icon={Layers3} />
            <LibraryNavigationDisclosure id="types" label={t("fileLibraryNavigationTypes")} icon={Shapes} items={librarySurface.types} emptyLabel={t("fileLibraryNavigationTypesEmpty")} />
            <LibraryNavigationDisclosure id="saved" label={t("fileLibraryNavigationSaved")} icon={Bookmark} items={librarySurface.savedViews} emptyLabel={t("fileLibraryNavigationSavedEmpty")} />
            <LibraryNavigationDisclosure id="tags" label={t("fileLibraryNavigationTags")} icon={Tag} items={librarySurface.tags} emptyLabel={t("fileLibraryNavigationTagsEmpty")} />
          </> : <p className="file-library-navigation-muted" data-file-library-navigation-library-state="unavailable">{t("fileLibraryNavigationLibraryUnavailable")}</p>}
        </div>
      </section> : null}

      {state.mode === "browse" && (favoritePlaces.length > 0 || macQuickFavorites.length > 0) ? <section className="file-library-navigation-section" data-nav-sec="favorites" aria-label={platform === "darwin" ? "个人收藏" : t("navFavorites")}>
        <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("favorites")} onClick={() => toggleSection("favorites")}>
          {platform !== "darwin" ? (isSectionOpen("favorites") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
          <span className="file-library-navigation-section-title">{platform === "darwin" ? "个人收藏" : t("navFavorites")}</span>
        </button>
        {isSectionOpen("favorites") ? <div className="file-library-navigation-list">
          {macQuickFavorites.map(({ entry, Icon }) => (
            <button key={entry.key} type="button" className={cn("file-library-navigation-item", isPlaceActive(entry.path) && "is-active")} disabled={!entry.openable}
              title={displayPathWithoutNamespace(entry.path)} onClick={() => void places.openPlace(entry)}>
              <Icon size={15} aria-hidden="true" /><span>{displayPathWithoutNamespace(entry.label)}</span>
            </button>
          ))}
          {favoritePlaces.map((entry) => (
            <button key={entry.key} type="button" className={cn("file-library-navigation-item", isPlaceActive(entry.path) && "is-active")} disabled={!entry.openable}
              title={displayPathWithoutNamespace(entry.path)} onClick={() => void places.openPlace(entry)}>
              {platform === "darwin" ? <Folder size={15} aria-hidden="true" /> : <Star size={15} aria-hidden="true" />}<span>{displayPathWithoutNamespace(entry.label)}</span>
            </button>
          ))}
        </div> : null}
      </section> : null}

      {state.mode === "browse" && platform !== "darwin" && recentPlaces.length > 0 ? <section className="file-library-navigation-section" data-nav-sec="recent" aria-label={t("navRecent")}>
        <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("recent")} onClick={() => toggleSection("recent")}>
          {isSectionOpen("recent") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />}
          <span className="file-library-navigation-section-title">{t("navRecent")}</span>
        </button>
        {isSectionOpen("recent") ? <div className="file-library-navigation-list">
          {recentPlaces.map((entry) => (
            <button key={entry.key} type="button" className={cn("file-library-navigation-item", isPlaceActive(entry.path) && "is-active")} disabled={!entry.openable}
              title={displayPathWithoutNamespace(entry.path)} onClick={() => void places.openPlace(entry)}>
              <Clock3 size={15} aria-hidden="true" /><span>{displayPathWithoutNamespace(entry.label)}</span>
            </button>
          ))}
        </div> : null}
      </section> : null}

      {windowsQuickAccess.length > 0 ? <section className="file-library-navigation-section" data-nav-sec="quick" aria-label={t("navQuickAccess")}>
        <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("quick")} onClick={() => toggleSection("quick")}>
          {isSectionOpen("quick") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />}
          <span className="file-library-navigation-section-title">{t("navQuickAccess")}</span>
        </button>
        {isSectionOpen("quick") ? <div className="file-library-navigation-list">
          {windowsQuickAccess.map(({ entry, Icon }) => (
            <button key={entry.key} type="button" className={cn("file-library-navigation-item", isPlaceActive(entry.path) && "is-active")} disabled={!entry.openable}
              title={displayPathWithoutNamespace(entry.path)} onClick={() => void places.openPlace(entry)}>
              <Icon size={15} aria-hidden="true" /><span>{displayPathWithoutNamespace(entry.label)}</span>
            </button>
          ))}
        </div> : null}
      </section> : null}

      {/* 智能视图（原型一等公民分组：星标与备注、文档、大型媒体、压缩包） */}
      {state.mode === "browse" ? <section className="file-library-navigation-section" data-nav-sec="smart" aria-label={t("navSmartViews")}>
        <div className="file-library-navigation-section-heading">
          <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("smart")} onClick={() => toggleSection("smart")}>
            {platform !== "darwin" ? (isSectionOpen("smart") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
            <span className="file-library-navigation-section-title">{t("navSmartViews")}</span>
          </button>
          <button type="button" className="zc-nav-inline-action" disabled={!activeFilter}
            onClick={() => applySmartFilter("")}>{t("navSmartClear")}</button>
        </div>
        {isSectionOpen("smart") ? <div className="file-library-navigation-list">
          <button type="button" className="file-library-navigation-item zc-smart-nav-item" onClick={event => setCollection({ tag: "", trigger: event.currentTarget })}>
            <Sparkles size={14} aria-hidden="true" />
            <span>{t("navSmartStarredNotes")}</span>
            {starredOrNotedCount > 0 ? <small className="zc-nav-item-count">{starredOrNotedCount}</small> : null}
          </button>
          {([[".pdf", FileText], [".mp4", Filter], [".zip", Package]] as const).map(([text, Icon]) => (
            <button type="button" key={text} className="file-library-navigation-item zc-smart-nav-item"
              disabled={activeFilter === undefined} aria-pressed={activeFilter === text} onClick={() => applySmartFilter(text)}>
              <Icon size={14} aria-hidden="true" />
              <span>{t("navSmartNameContains").replace("{text}", text)}</span>
            </button>
          ))}
        </div> : null}
      </section> : null}

      {/* 彩色标签（原型一等公民分组：6 色圆点 + 管理新建） */}
      {state.mode === "browse" ? <section className="file-library-navigation-section" data-nav-sec="tags" aria-label={t("navColorTags")}>
        <div className="file-library-navigation-section-heading">
          <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("tags")} onClick={() => toggleSection("tags")}>
            {platform !== "darwin" ? (isSectionOpen("tags") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
            <span className="file-library-navigation-section-title">{platform === "darwin" ? t("inspectorTagsLabel") : t("navColorTags")}</span>
          </button>
          <button type="button" className="zc-nav-inline-action" onClick={event => setCollection({ tag: "*", trigger: event.currentTarget })}>{t("navManageTags")}</button>
        </div>
        {collection && <MarkCollection initial={collection.tag} t={t} onClose={() => setCollection(undefined)} restoreFocus={() => collection.trigger} openPlace={openPlace} />}
        {isSectionOpen("tags") ? <div className="file-library-navigation-list">
          {allBrowseTags.map((tag) => {
            const label = resolveBrowseTagLabel(tag, t);
            const cnt = tagCounts[tag.id] ?? 0;
            return (
              <button key={tag.id} type="button" className="file-library-navigation-item zc-tag-nav-item" onClick={event => setCollection({ tag: tag.id, trigger: event.currentTarget })}>
                <i className="zc-tag-dot" style={{ backgroundColor: tag.color }} aria-hidden="true" />
                <span>{label}</span>
                {cnt > 0 ? <small className="zc-nav-item-count">{cnt}</small> : null}
              </button>
            );
          })}
        </div> : null}
      </section> : null}

      {/* 本机卷（始终保留分组头与刷新按钮，保证空态/加载失败均可直达刷新）与外部设备分组 */}
      {state.mode === "browse" ? <section className="file-library-navigation-section" data-nav-sec="volumes" aria-label={platform === "darwin" ? t("fileLibraryNavigationLocationsMac") : t("navThisComputer")}>
        <div className="file-library-navigation-section-heading">
          <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("volumes")} onClick={() => toggleSection("volumes")}>
            {platform !== "darwin" ? (isSectionOpen("volumes") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
            <span className="file-library-navigation-section-title">{platform === "darwin" ? t("fileLibraryNavigationLocationsMac") : t("navThisComputer")}</span>
          </button>
          {platform !== "darwin" ? <button type="button" className="zc-nav-refresh-btn" aria-label={t("filesRefreshVolumes")} title={t("filesRefreshVolumes")} disabled={mounted.loading} onClick={() => void mounted.refresh(true)}><RotateCw size={11.5} aria-hidden="true" /></button> : null}
        </div>
        {mounted.failed ? <p role="status" className="file-library-navigation-muted">{t("filesVolumesUnavailable")}</p> : null}
        {!mounted.loading && !mounted.failed && mounted.locations.length === 0 ? (
          <p className="file-library-navigation-muted">{t("filesVolumesEmpty")}</p>
        ) : null}
        {isSectionOpen("volumes") && (localVolumes.length > 0 || externalVolumes.length === 0) ? (
          <div className="file-library-navigation-list">
            <MountedVolumeList mounted={{ ...mounted, locations: localVolumes }} t={t} onOpen={openVolume} />
          </div>
        ) : null}
      </section> : null}

      {state.mode === "browse" && externalVolumes.length > 0 ? <section className="file-library-navigation-section" data-nav-sec="external" aria-label={t("navExternalDevices")}>
        <div className="file-library-navigation-section-heading">
          <button type="button" className="zc-nav-collapse-head" aria-expanded={isSectionOpen("external")} onClick={() => toggleSection("external")}>
            {platform !== "darwin" ? (isSectionOpen("external") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
            <span className="file-library-navigation-section-title">{t("navExternalDevices")}</span>
          </button>
        </div>
        {isSectionOpen("external") ? <div className="file-library-navigation-list">
          <MountedVolumeList mounted={{ ...mounted, locations: externalVolumes }} t={t} onOpen={openVolume} />
        </div> : null}
      </section> : null}

      {treeLocation && pane && !(platform === "darwin" && (state.workspace.session.presentation.viewMode ?? "columns") === "columns") ? <DirectoryTree
        controller={controller}
        location={treeLocation}
        currentPath={treeCurrentPath}
        currentTargetKey={currentTargetKey}
        rootPath={treeRootPath}
        paneId={pane.id}
        platform={platform}
        navigationError={treeNavigationError}
        onNavigationError={(error) => setTreeNavigationError(error)}
        t={t}
      /> : null}
      {treeNavigationError !== null && !treeLocation ? <p className="file-library-navigation-muted flex items-center gap-1" role="status"><CircleAlert size={14} aria-hidden="true" />{describeDirectoryTreeError(treeNavigationError, t)}</p> : null}

      {platform !== "darwin" || state.mode === "library" || mounted.locations.length === 0 ? (
        <section className="file-library-navigation-section" data-nav-sec="managed-locations" aria-labelledby={pane ? `file-library-navigation-locations-heading-${pane.id}` : "file-library-navigation-locations-heading"}>
          <div className="file-library-navigation-section-heading">
            <button type="button" className="zc-nav-collapse-head" aria-expanded={mounted.locations.length === 0 || isSectionOpen("managedLocations")} onClick={() => toggleSection("managedLocations")}>
              {mounted.locations.length > 0 ? (isSectionOpen("managedLocations") ? <ChevronDown size={11} aria-hidden="true" /> : <ChevronRight size={11} aria-hidden="true" />) : null}
              <h3 id={pane ? `file-library-navigation-locations-heading-${pane.id}` : "file-library-navigation-locations-heading"} className="file-library-navigation-section-title">{locationsLabel}</h3>
            </button>
          </div>
          {locationsLoading && locations.length === 0 ? <p className="file-library-navigation-muted" role="status">{t("fileLibraryNavigationLocationsLoading")}</p> : null}
          {locationsFailed && locations.length === 0 ? <p className="file-library-navigation-muted" role="status"><CircleAlert size={14} aria-hidden="true" />{t("fileLibraryNavigationLocationsFailed")}</p> : null}
          {!locationsLoading && !locationsFailed && visibleLocations.length === 0 ? <p className="file-library-navigation-muted">{state.mode === "library" ? t("fileLibraryNavigationManagedLocationsEmpty") : t("fileLibraryNavigationLocationsEmpty")}</p> : null}
          {(mounted.locations.length === 0 || state.mode === "library" || isSectionOpen("managedLocations")) ? (
            <div className="file-library-navigation-location-groups">
              {locationGroups.map((group) => (
                <div key={group.id} className="file-library-navigation-location-group" data-file-library-location-group={group.id}>
                  <h4 className="file-library-navigation-location-group-title">{locationGroupLabel(group.id, t)}</h4>
                  <div className="file-library-navigation-list">
                    {group.locations.map((location) => {
                      const libraryEntry = state.mode === "library"
                        ? managedLocationByIdentity.get(locationIdentity(location))
                        : undefined;
                      if (state.mode === "library" && libraryEntry === undefined) return null;
                      return (
                        <LocationNavigationItem
                          key={locationIdentity(location)}
                          location={location}
                          onActivate={libraryEntry?.activate ?? (() => controller.browseLocation(location.ref))}
                          navigationId={libraryEntry?.id}
                          active={libraryEntry?.active ?? false}
                          mode={state.mode}
                          t={t}
                        />
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          ) : null}
        </section>
      ) : null}

      <p className="file-library-navigation-footnote">{t("fileLibraryNavigationAuthorityNote")}</p>
    </nav>
  );

  if (layout === "drawer") {
    return (
      <SideSheet
        open
        title={t("fileLibraryNavigationTitle")}
        description={t("fileLibraryNavigationDescription")}
        onClose={onClose}
        closeLabel={t("fileLibraryNavigationClose")}
        side="left"
        modalId="file-library-navigation"
        restoreFocus={() => query("[data-file-library-nav-toggle]")}
      >
        {navigation}
      </SideSheet>
    );
  }
  return navigation;
}

function LibraryNavigationButton({ item, icon: Icon }: { item: LibraryNavigationEntry; icon: LucideIcon }) {
  return (
    <button
      className={cn("file-library-navigation-item", item.active && "is-active")}
      type="button"
      aria-current={item.active ? "page" : undefined}
      data-file-library-navigation-item={item.id}
      onClick={item.activate}
    >
      <Icon size={16} aria-hidden="true" />
      <span>{item.label}</span>
    </button>
  );
}

function LibraryNavigationDisclosure({
  id,
  label,
  icon: Icon,
  items,
  emptyLabel
}: {
  id: string;
  label: string;
  icon: LucideIcon;
  items: readonly LibraryNavigationEntry[];
  emptyLabel: string;
}) {
  const [open, setOpen] = useState(true);
  return (
    <section data-file-library-navigation-group={id}>
      <button
        className="file-library-navigation-group-toggle"
        type="button"
        aria-expanded={open}
        data-file-library-navigation-group-toggle={id}
        onClick={() => setOpen((value) => !value)}
      >
        <Icon size={16} aria-hidden="true" />
        <span>{label}</span>
      </button>
      <div
        className="file-library-navigation-group-body"
        data-open={open ? "true" : "false"}
        aria-hidden={!open}
        inert={!open ? true : undefined}
      >
        <div>
          {items.length > 0 ? <div className="file-library-navigation-list file-library-navigation-sublist">
            {items.map((item) => <LibraryNavigationButton key={item.id} item={item} icon={Tag} />)}
          </div> : <p className="file-library-navigation-muted file-library-navigation-empty-child">{emptyLabel}</p>}
        </div>
      </div>
    </section>
  );
}

function LocationNavigationItem({
  location,
  onActivate,
  navigationId,
  active,
  mode,
  t
}: {
  location: LocationDescriptor;
  onActivate: () => void | Promise<unknown>;
  navigationId?: string;
  active?: boolean;
  mode: "library" | "browse";
  t: Translator;
}) {
  const activatable = isLocationNavigationActivatable(location, mode);
  const browseUnavailable = mode === "browse" && !activatable;
  const status = locationAvailabilityLabel(location.availability, t);
  const managedLabel = location.ref.kind === "managed"
    ? t("fileLibraryNavigationManaged")
    : t("fileLibraryNavigationUnmanaged");
  const Icon = location.kind === "cloud_provider"
    ? Cloud
    : location.kind === "network"
      ? Network
      : location.ref.kind === "managed"
        ? HardDrive
        : Folder;

  return (
    <div className={cn("file-library-navigation-location", browseUnavailable && "is-unavailable", active && "is-active")} data-file-library-location={locationIdentity(location)} data-file-library-location-managed={location.ref.kind === "managed" ? "true" : "false"}>
      <button
        className="file-library-navigation-location-button"
        type="button"
        disabled={!activatable}
        aria-label={`${location.displayName}, ${managedLabel}, ${status}`}
        aria-current={active ? "page" : undefined}
        data-file-library-navigation-item={navigationId}
        onClick={() => void onActivate()}
      >
        <Icon size={15} aria-hidden="true" />
        <span className="file-library-navigation-location-copy">
          <strong>{location.displayName}</strong>
          <small>{managedLabel} · {status}</small>
        </span>
      </button>
    </div>
  );
}

function locationGroupLabel(group: LocationPresentationGroupId, t: Translator) {
  switch (group) {
    case "this_pc": return t("fileLibraryNavigationGroupThisPc");
    case "locations": return t("fileLibraryNavigationGroupLocations");
    case "providers": return t("fileLibraryNavigationGroupProviders");
    case "network": return t("fileLibraryNavigationGroupNetwork");
    case "cloud": return t("fileLibraryNavigationGroupCloud");
    default: return t("fileLibraryNavigationGroupOther");
  }
}
