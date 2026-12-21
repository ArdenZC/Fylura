import { workbenchTargetKey, type WorkbenchSnapshot } from "./workbenchModel";
import type { WorkspacePlatform } from "../../../types/fileWorkspace";
import {
  parseWorkspaceRestoreMetadata,
  serializeWorkspaceRestoreMetadata,
  type WorkspaceRestoreMetadata,
} from "../../../fileWorkspace/workspaceSession";

const WORKSPACE_STORAGE_KEY = "fylura:file-library-workbench:v1";
const LEGACY_WORKSPACE_STORAGE_KEY = "zen-canvas:file-library-workbench:v1";
const TREE_STORAGE_PREFIX = "fylura:file-library-tree:v1:";
const LEGACY_TREE_STORAGE_PREFIX = "zen-canvas:file-library-tree:v1:";
const WORKSPACE_VERSION = 2;
const MAX_TABS = 8;
const MAX_PANES_PER_TAB = 4;
const MAX_PATH_LENGTH = 4096;
const MAX_SNAPSHOT_LENGTH = 128 * 1024;
export const MAX_PERSISTED_TREE_PATHS = 24;

export interface PersistedWorkbenchPane {
  id: string;
  path: string;
  restore: WorkspaceRestoreMetadata | null;
}

export interface PersistedWorkbenchTab {
  id: string;
  panes: PersistedWorkbenchPane[];
  activePaneIndex: number;
  paneCount: number;
  layout: "columns" | "grid";
  columnSizes: number[];
  rowSizes: number[];
}

export interface PersistedWorkbench {
  version: 2;
  tabs: PersistedWorkbenchTab[];
  activeTabIndex: number;
}

function validSizes(value: unknown, count: number): value is number[] {
  return Array.isArray(value) && value.length === count && value.every(
    (size) => typeof size === "number" && Number.isFinite(size) && size >= 0.1 && size <= 10,
  );
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasOnlyKeys(value: Record<string, unknown>, allowed: string[]) {
  return Object.keys(value).every((key) => allowed.includes(key));
}

function isStableId(value: unknown): value is string {
  return typeof value === "string" && /^[a-zA-Z0-9_-]{1,48}$/.test(value);
}

function localStorageOrNull(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

function readWithLegacyStorageKey(storage: Storage, key: string, legacyKey: string) {
  const currentValue = storage.getItem(key);
  if (currentValue !== null) return currentValue;
  const legacyValue = storage.getItem(legacyKey);
  if (legacyValue === null) return null;
  try {
    storage.setItem(key, legacyValue);
    if (storage.getItem(key) === legacyValue) storage.removeItem(legacyKey);
  } catch {
    // Keep using the readable legacy value if browser storage is full or read-only.
  }
  return legacyValue;
}

function parsePersistedPane(value: unknown): PersistedWorkbenchPane | null {
  if (
    !isRecord(value) ||
    !hasOnlyKeys(value, ["id", "path", "restore"]) ||
    !isStableId(value.id) ||
    typeof value.path !== "string" ||
    value.path.length > MAX_PATH_LENGTH
  )
    return null;

  let restore: WorkspaceRestoreMetadata | null = null;
  if (value.restore !== null) {
    const parsed = parseWorkspaceRestoreMetadata(value.restore);
    if (!parsed.ok) return null;
    restore = parsed.metadata;
  }

  return { id: value.id, path: value.path, restore };
}

export function parsePersistedWorkbench(value: unknown): PersistedWorkbench | null {
  if (
    !isRecord(value) ||
    !hasOnlyKeys(value, ["version", "tabs", "activeTabIndex"]) ||
    (value.version !== 1 && value.version !== WORKSPACE_VERSION) ||
    !Array.isArray(value.tabs) ||
    value.tabs.length < 1 ||
    value.tabs.length > MAX_TABS ||
    !Number.isSafeInteger(value.activeTabIndex) ||
    (value.activeTabIndex as number) < 0 ||
    (value.activeTabIndex as number) >= value.tabs.length
  )
    return null;

  const ids = new Set<string>();
  const tabs: PersistedWorkbenchTab[] = [];
  for (const rawTab of value.tabs) {
    if (
      !isRecord(rawTab) ||
      !hasOnlyKeys(rawTab, value.version === 1 ? ["id", "panes", "activePaneIndex", "dual"] : ["id", "panes", "activePaneIndex", "paneCount", "layout", "columnSizes", "rowSizes"]) ||
      !isStableId(rawTab.id) ||
      ids.has(rawTab.id) ||
      !Array.isArray(rawTab.panes) ||
      rawTab.panes.length < 1 ||
      rawTab.panes.length > MAX_PANES_PER_TAB ||
      !Number.isSafeInteger(rawTab.activePaneIndex) ||
      (rawTab.activePaneIndex as number) < 0 ||
      (rawTab.activePaneIndex as number) >= rawTab.panes.length ||
      (value.version === 1
        ? (rawTab.panes.length > 2 || typeof rawTab.dual !== "boolean" || (rawTab.dual && rawTab.panes.length !== 2))
        : (!Number.isInteger(rawTab.paneCount) || (rawTab.paneCount as number) < 1 ||
           (rawTab.paneCount as number) > rawTab.panes.length ||
           (rawTab.activePaneIndex as number) >= (rawTab.paneCount as number) ||
           !["columns", "grid"].includes(rawTab.layout as string) ||
           !validSizes(rawTab.columnSizes, 4) || !validSizes(rawTab.rowSizes, 2)))
    )
      return null;
    ids.add(rawTab.id);

    const panes: PersistedWorkbenchPane[] = [];
    for (const rawPane of rawTab.panes) {
      const pane = parsePersistedPane(rawPane);
      if (!pane || ids.has(pane.id)) return null;
      ids.add(pane.id);
      panes.push(pane);
    }
    tabs.push({
      id: rawTab.id,
      panes,
      activePaneIndex: value.version === 1 && !rawTab.dual ? 0 : rawTab.activePaneIndex as number,
      paneCount: value.version === 1 ? (rawTab.dual ? 2 : 1) : rawTab.paneCount as number,
      layout: value.version === 1 ? "columns" : rawTab.layout as "columns" | "grid",
      columnSizes: value.version === 1 ? [1, 1, 1, 1] : [...rawTab.columnSizes as number[]],
      rowSizes: value.version === 1 ? [1, 1] : [...rawTab.rowSizes as number[]],
    });
  }

  return {
    version: WORKSPACE_VERSION,
    tabs,
    activeTabIndex: value.activeTabIndex as number,
  };
}

/** Pure presence check for initial render. Migration and validation stay in the restore effect. */
export function hasWorkbenchToRestore(storage: Storage | null = localStorageOrNull()): boolean {
  if (!storage) return false;
  try {
    return storage.getItem(WORKSPACE_STORAGE_KEY) !== null
      || storage.getItem(LEGACY_WORKSPACE_STORAGE_KEY) !== null;
  } catch {
    // Let the normal restore path handle an inaccessible store.
    return true;
  }
}

export function readPersistedWorkbench(
  storage: Storage | null = localStorageOrNull(),
): PersistedWorkbench | null {
  if (!storage) return null;
  try {
    const raw = readWithLegacyStorageKey(
      storage,
      WORKSPACE_STORAGE_KEY,
      LEGACY_WORKSPACE_STORAGE_KEY,
    );
    if (!raw || raw.length > MAX_SNAPSHOT_LENGTH) return null;
    return parsePersistedWorkbench(JSON.parse(raw));
  } catch {
    return null;
  }
}

export function writePersistedWorkbench(
  value: unknown,
  storage: Storage | null = localStorageOrNull(),
) {
  if (!storage) return false;
  const parsed = parsePersistedWorkbench(value);
  if (!parsed) return false;
  try {
    const serialized = JSON.stringify(parsed);
    if (serialized.length > MAX_SNAPSHOT_LENGTH) return false;
    storage.setItem(WORKSPACE_STORAGE_KEY, serialized);
    storage.removeItem(LEGACY_WORKSPACE_STORAGE_KEY);
    return true;
  } catch {
    return false;
  }
}

/**
 * Projects navigation intent only. Session refs, Browse pages, transfer
 * tickets, operation previews, and pending mutations are not serializable here.
 */
export function serializeWorkbenchSnapshot(
  snapshot: WorkbenchSnapshot,
  platform: WorkspacePlatform | null,
): PersistedWorkbench | null {
  if (snapshot.tabs.length < 1 || snapshot.tabs.length > MAX_TABS) return null;
  const activeTabIndex = snapshot.tabs.findIndex(
    (tab) => tab.id === snapshot.activeTabId,
  );
  if (activeTabIndex < 0) return null;

  const tabs: PersistedWorkbenchTab[] = [];
  for (const tab of snapshot.tabs) {
    if (
      !isStableId(tab.id) ||
      tab.panes.length < 1 ||
      tab.panes.length > MAX_PANES_PER_TAB ||
      tab.paneCount < 1 || tab.paneCount > tab.panes.length
    )
      return null;
    const activePaneIndex = tab.panes.findIndex(
      (pane) => pane.id === tab.activePaneId,
    );
    if (activePaneIndex < 0) return null;

    const panes: PersistedWorkbenchPane[] = [];
    for (const pane of tab.panes) {
      if (!isStableId(pane.id) || pane.path.length > MAX_PATH_LENGTH)
        return null;
      const workspace = pane.controller.workspace;
      let restore = workspace.session.serializeRestoreMetadata();
      const currentTarget = workspace.session.currentTarget;
      const currentTargetKey = workbenchTargetKey(currentTarget);
      const pathMatchesTarget = currentTarget !== null && pane.pathTargetKey === currentTargetKey;
      if (
        restore === null &&
        platform !== null &&
        currentTarget?.kind === "browse" &&
        pathMatchesTarget &&
        pane.path.trim().length > 0
      ) {
        restore = serializeWorkspaceRestoreMetadata({
          kind: "browse",
          platform,
          routingHint: pane.path,
          displayHint: pane.path,
        });
      }
      panes.push({
        id: pane.id,
        path: pathMatchesTarget
          ? pane.path
          : restore?.locator.kind === "browse"
            ? restore.locator.routingHint
            : "",
        restore,
      });
    }
    tabs.push({
      id: tab.id,
      panes,
      activePaneIndex,
      paneCount: tab.paneCount,
      layout: tab.layout,
      columnSizes: tab.columnSizes,
      rowSizes: tab.rowSizes,
    });
  }
  const parsed = parsePersistedWorkbench({
    version: WORKSPACE_VERSION,
    tabs,
    activeTabIndex,
  });
  return parsed;
}

function validTreePaneId(paneId: string) {
  return isStableId(paneId);
}

function treeStorageKey(paneId: string) {
  return `${TREE_STORAGE_PREFIX}${paneId}`;
}

function legacyTreeStorageKey(paneId: string) {
  return `${LEGACY_TREE_STORAGE_PREFIX}${paneId}`;
}

/** Reads a small, non-authoritative set of expanded tree paths for one pane. */
export function readExpandedTreePaths(paneId: string): string[] {
  if (!validTreePaneId(paneId)) return [];
  const storage = localStorageOrNull();
  if (!storage) return [];
  try {
    const raw = readWithLegacyStorageKey(
      storage,
      treeStorageKey(paneId),
      legacyTreeStorageKey(paneId),
    );
    if (!raw || raw.length > 128 * 1024) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const paths = [...new Set(parsed.filter(
      (path): path is string =>
        typeof path === "string" && path.length > 0 && path.length <= MAX_PATH_LENGTH,
    ))].slice(0, MAX_PERSISTED_TREE_PATHS);
    return paths;
  } catch {
    return [];
  }
}

/** Stores display/routing paths only; never Browse refs or write authority. */
export function writeExpandedTreePaths(paneId: string, paths: string[]) {
  if (!validTreePaneId(paneId)) return false;
  const storage = localStorageOrNull();
  if (!storage) return false;
  const bounded = [...new Set(paths.filter(
    (path) => typeof path === "string" && path.length > 0 && path.length <= MAX_PATH_LENGTH,
  ))].slice(0, MAX_PERSISTED_TREE_PATHS);
  try {
    const serialized = JSON.stringify(bounded);
    if (serialized.length > 128 * 1024) return false;
    storage.setItem(treeStorageKey(paneId), serialized);
    storage.removeItem(legacyTreeStorageKey(paneId));
    return true;
  } catch {
    return false;
  }
}

/** Removes only one pane's bounded, display-only tree expansion preference. */
export function clearExpandedTreePaths(paneId: string) {
  if (!validTreePaneId(paneId)) return false;
  const storage = localStorageOrNull();
  if (!storage) return false;
  try {
    storage.removeItem(treeStorageKey(paneId));
    storage.removeItem(legacyTreeStorageKey(paneId));
    return true;
  } catch {
    return false;
  }
}

/** Named snapshots use exactly the same navigation-only schema as startup. */
export interface NamedWorkspace {
  name: string;
  snapshot: PersistedWorkbench;
}

const NAMED_KEY = "fylura:file-library-workbench:named:v1";
const MAX_NAMED_LENGTH = 1024 * 1024;
export const MAX_WORKSPACES = 24;
export const MAX_WORKSPACE_NAME = 64;

function parseNamedWorkspaces(value: unknown): NamedWorkspace[] | null {
  if (!Array.isArray(value) || value.length > MAX_WORKSPACES) return null;
  const names = new Set<string>();
  const result: NamedWorkspace[] = [];
  for (const entry of value) {
    if (!isRecord(entry) || !hasOnlyKeys(entry, ["name", "snapshot"])) return null;
    const { name } = entry;
    if (typeof name !== "string" || !name || name.trim() !== name ||
        name.length > MAX_WORKSPACE_NAME || names.has(name.toLowerCase())) return null;
    const snapshot = parsePersistedWorkbench(entry.snapshot);
    if (!snapshot || JSON.stringify(snapshot).length > MAX_SNAPSHOT_LENGTH) return null;
    names.add(name.toLowerCase());
    result.push({ name, snapshot });
  }
  return result;
}

export function readNamedWorkspaces(storage = localStorageOrNull()): NamedWorkspace[] | null {
  if (!storage) return null;
  try {
    const raw = storage.getItem(NAMED_KEY);
    if (raw === null) return [];
    return raw.length <= MAX_NAMED_LENGTH ? parseNamedWorkspaces(JSON.parse(raw)) : null;
  } catch {
    return null;
  }
}

export function writeNamedWorkspaces(entries: NamedWorkspace[], storage = localStorageOrNull()) {
  if (!storage) return false;
  try {
    const validated = parseNamedWorkspaces(entries);
    if (!validated) return false;
    const raw = JSON.stringify(validated);
    if (raw.length > MAX_NAMED_LENGTH) return false;
    storage.setItem(NAMED_KEY, raw);
    return true;
  } catch {
    return false;
  }
}
