import { useSyncExternalStore } from "react";
import { tauriApi } from "../../../api/tauriApi";
import type { Translator } from "../../../types/ui";

export interface BrowseTagOption {
  id: string;
  labelKey?: "tagPresetDesign" | "tagPresetTeaching" | "tagPresetReview" | "tagPresetFinance" | "tagPresetArchive" | "tagPresetPriority";
  customName?: string;
  color: string;
}

export interface BrowsePersonalMark {
  starred: boolean;
  note: string;
  tagIds: string[];
  updatedAt: number;
}

export const DEFAULT_BROWSE_TAGS: readonly BrowseTagOption[] = [
  { id: "design", labelKey: "tagPresetDesign", color: "#ef4444" },
  { id: "teaching", labelKey: "tagPresetTeaching", color: "#f97316" },
  { id: "review", labelKey: "tagPresetReview", color: "#2563eb" },
  { id: "finance", labelKey: "tagPresetFinance", color: "#16a34a" },
  { id: "archive", labelKey: "tagPresetArchive", color: "#8b5cf6" },
  { id: "priority", labelKey: "tagPresetPriority", color: "#0d9488" }
];

const STORAGE_KEY = "fylura:browse-personal-marks-v1";
const CUSTOM_TAGS_KEY = "fylura:browse-custom-tags-v1";
const listeners = new Set<() => void>();

let cachedMarks: Record<string, BrowsePersonalMark> | null = null;
let cachedCustomTags: BrowseTagOption[] | null = null;

export function normalizeMarkKey(pathOrName: string): string {
  return pathOrName.replace(/\\/g, "/").replace(/\/+$/, "").trim().toLowerCase();
}

function loadMarksMap(): Record<string, BrowsePersonalMark> {
  if (cachedMarks) return cachedMarks;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    cachedMarks = raw ? (JSON.parse(raw) as Record<string, BrowsePersonalMark>) : {};
  } catch {
    cachedMarks = {};
  }
  return cachedMarks!;
}

function saveMarksMap(next: Record<string, BrowsePersonalMark>) {
  cachedMarks = next;
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Keep session state when storage is unavailable.
  }
  listeners.forEach((listener) => listener());
}

export function getCustomBrowseTags(): BrowseTagOption[] {
  if (cachedCustomTags) return cachedCustomTags;
  try {
    const raw = window.localStorage.getItem(CUSTOM_TAGS_KEY);
    cachedCustomTags = raw ? (JSON.parse(raw) as BrowseTagOption[]) : [];
  } catch {
    cachedCustomTags = [];
  }
  return cachedCustomTags!;
}

export function getAllBrowseTags(): BrowseTagOption[] {
  return [...DEFAULT_BROWSE_TAGS, ...getCustomBrowseTags()];
}

export function addCustomBrowseTag(name: string, color = "#3b82f6"): BrowseTagOption | null {
  const trimmed = name.trim();
  if (!trimmed) return null;
  const id = `custom:${trimmed.toLowerCase()}`;
  const existing = getAllBrowseTags().find((t) => t.id === id || t.customName?.toLowerCase() === trimmed.toLowerCase());
  if (existing) return existing;
  const created: BrowseTagOption = { id, customName: trimmed, color };
  cachedCustomTags = [...getCustomBrowseTags(), created];
  try {
    window.localStorage.setItem(CUSTOM_TAGS_KEY, JSON.stringify(cachedCustomTags));
  } catch {
    // Session fallback.
  }
  void tauriApi.createUserTag({ displayName: trimmed, colorToken: "blue" }).catch(() => undefined);
  listeners.forEach((listener) => listener());
  return created;
}

export function getBrowseMark(pathOrName: string | undefined): BrowsePersonalMark | null {
  if (!pathOrName) return null;
  const map = loadMarksMap();
  return map[normalizeMarkKey(pathOrName)] ?? null;
}

export function updateBrowseMark(
  pathOrName: string,
  updater: (current: BrowsePersonalMark) => Partial<BrowsePersonalMark>,
  displayName?: string
): BrowsePersonalMark {
  const key = normalizeMarkKey(pathOrName);
  const map = loadMarksMap();
  const prev = map[key] ?? { starred: false, note: "", tagIds: [], updatedAt: 0 };
  const patch = updater(prev);
  const next: BrowsePersonalMark = {
    starred: patch.starred ?? prev.starred,
    note: patch.note ?? prev.note,
    tagIds: patch.tagIds ?? prev.tagIds,
    updatedAt: Date.now()
  };
  const nextMap = { ...map };
  if (!next.starred && !next.note.trim() && next.tagIds.length === 0) {
    delete nextMap[key];
  } else {
    nextMap[key] = next;
  }
  saveMarksMap(nextMap);

  // Best-effort sync to durable File Library personal metadata when file is indexed.
  if (displayName && (patch.starred !== undefined || patch.note !== undefined)) {
    void tauriApi.searchFiles(displayName, 8).then(async (records) => {
      const match = records.find((r) => normalizeMarkKey(r.path) === key);
      if (!match) return;
      const current = await tauriApi.personalMetadata({ kind: "get", fileId: match.id });
      if (!current.metadata?.editable) return;
      await tauriApi.personalMetadata({
        kind: "update",
        fileId: match.id,
        note: next.note,
        favorite: next.starred,
        expectedRevision: current.metadata.revision
      });
    }).catch(() => undefined);
  }
  return next;
}

export function countBrowseMarksByTag(): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const mark of Object.values(loadMarksMap())) {
    for (const tagId of mark.tagIds) {
      counts[tagId] = (counts[tagId] ?? 0) + 1;
    }
  }
  return counts;
}

export function countStarredOrNotedBrowseMarks(): number {
  return Object.values(loadMarksMap()).filter((m) => m.starred || m.note.trim().length > 0).length;
}

export function resolveBrowseTagLabel(tag: BrowseTagOption, t: Translator): string {
  if (tag.customName) return tag.customName;
  return tag.labelKey ? t(tag.labelKey) : tag.id;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function getSnapshot() {
  return cachedMarks;
}

export function useBrowsePersonalMarksSnapshot() {
  return useSyncExternalStore(
    subscribe,
    () => {
      loadMarksMap();
      return getSnapshot();
    },
    () => getSnapshot()
  );
}
