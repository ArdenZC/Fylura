import { useEffect, useState } from "react";
import { create } from "zustand";
import { tauriApi } from "../api/tauriApi";
import type { DashboardStats, LibraryScope, ScanRootSetting } from "../types/domain";
import { readableError } from "../utils/viewHelpers";
import { useAppStore } from "./useAppStore";

export const LIBRARY_SCOPE_STORAGE_KEY = "zc-library-scope";
const LIBRARY_SCOPE_STORAGE_VERSION = 1;
export const defaultLibraryScope: LibraryScope = { kind: "current_scan", roots: [] };

function browserLocalStorage(): Storage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function isLibraryScope(value: unknown): value is LibraryScope {
  if (!value || typeof value !== "object" || !("kind" in value)) return false;
  const scope = value as Partial<LibraryScope>;
  if (scope.kind === "all") return true;
  if (scope.kind === "roots") return isStringArray(scope.roots);
  if (scope.kind === "current_scan") {
    return isStringArray(scope.roots)
      && (!("scanSessionId" in scope) || typeof scope.scanSessionId === "string" || scope.scanSessionId === undefined);
  }
  return false;
}

export function readPersistedLibraryScope(): LibraryScope {
  const raw = browserLocalStorage()?.getItem(LIBRARY_SCOPE_STORAGE_KEY);
  if (!raw) return defaultLibraryScope;

  try {
    const parsed = JSON.parse(raw) as unknown;
    if (isLibraryScope(parsed)) return parsed;
    if (
      parsed && typeof parsed === "object"
      && "version" in parsed && parsed.version === LIBRARY_SCOPE_STORAGE_VERSION
      && "scope" in parsed && isLibraryScope(parsed.scope)
    ) {
      return parsed.scope;
    }
    return defaultLibraryScope;
  } catch {
    return defaultLibraryScope;
  }
}

function persistLibraryScope(scope: LibraryScope) {
  try {
    browserLocalStorage()?.setItem(
      LIBRARY_SCOPE_STORAGE_KEY,
      JSON.stringify({ version: LIBRARY_SCOPE_STORAGE_VERSION, scope })
    );
  } catch {
    // State remains authoritative for this session when storage is unavailable or full.
  }
}

export const emptyStats: DashboardStats = {
  totalFiles: 0,
  totalSize: 0,
  diskTotalSize: 0,
  diskFreeSize: 0,
  diskUsageRatio: 0,
  duplicateFiles: 0,
  largeFiles: 0,
  sensitiveFiles: 0,
  needsConfirmation: 0,
  byType: {},
  byLifecycle: {},
  lastScannedAt: null
};

// Only the user's scope preference is shared. Query V2 owns pane results.
interface ManagedScope {
  scope: LibraryScope;
  setScope: (scope: LibraryScope) => void;
  adoptConfiguredRootsIfScopeEmpty: (roots: ScanRootSetting[]) => boolean;
  setCurrentScanScope: (roots: string[], scanSessionId?: string) => void;
}

export const useManagedScope = create<ManagedScope>((set, get) => ({
  scope: readPersistedLibraryScope(),
  setScope: (scope) => {
    persistLibraryScope(scope);
    set({ scope });
  },
  adoptConfiguredRootsIfScopeEmpty: (roots) => {
    const currentScope = get().scope;
    const hasConfiguredRoot = roots.some((root) => root.enabled && root.path.trim());
    if (!hasConfiguredRoot
      || currentScope.kind !== "current_scan"
      || currentScope.roots.length > 0
      || currentScope.scanSessionId) return false;

    get().setScope({ kind: "all" });
    return true;
  },
  setCurrentScanScope: (roots, scanSessionId) => {
    const scope: LibraryScope = {
      kind: "current_scan",
      roots,
      ...(scanSessionId ? { scanSessionId } : {})
    };
    persistLibraryScope(scope);
    set({ scope });
  },
}));

type Refresh = () => Promise<void>;
const visibleProjections = new Set<Refresh>();

export function useManagedRefresh(refresh: Refresh) {
  useEffect(() => {
    visibleProjections.add(refresh);
    return () => { visibleProjections.delete(refresh); };
  }, [refresh]);
}

export async function refreshManagedViews() {
  await Promise.all([...visibleProjections].map((refresh) => refresh()));
}

export function useDashboardStats(scope: LibraryScope | null) {
  const [stats, setStats] = useState(emptyStats);
  useEffect(() => {
    if (!scope) return;
    let epoch = 0;
    const load = async () => {
      const current = ++epoch;
      try {
        const result = await tauriApi.getStatsSummary(scope);
        if (epoch === current) setStats(result);
      } catch (error) {
        if (epoch !== current) return;
        setStats(emptyStats);
        useAppStore.getState().showError(readableError(error));
      }
    };
    visibleProjections.add(load);
    void load();
    return () => { ++epoch; visibleProjections.delete(load); };
  }, [scope]);
  return scope ? stats : emptyStats;
}
