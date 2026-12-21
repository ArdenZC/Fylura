import { useSyncExternalStore } from "react";
import type { Translator } from "../../../types/ui";

export interface BrowseTagOption {
  id: string;
  labelKey?: "tagPresetDesign" | "tagPresetTeaching" | "tagPresetReview" | "tagPresetFinance" | "tagPresetArchive" | "tagPresetPriority";
  customName?: string;
  color: string;
}

export interface BrowsePersonalMark {
  alias?: string;
  starred: boolean;
  note: string;
  tagIds: string[];
  updatedAt: number;
  displayPath?: string;
  replaced?: boolean;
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

const unavailableMarks: Record<string, BrowsePersonalMark> = {};
let cachedMarks: Record<string, BrowsePersonalMark> | null = null;
let cachedCustomTags: BrowseTagOption[] | null = null;

// V1 path records remain visible in the collection, but cannot be matched to
// live files. Only the backend can supply a fingerprint for an ephemeral ref.
export interface MarkTarget { key: string; displayPath: string }

function loadMarksMap(): Record<string, BrowsePersonalMark> {
  if (!cachedMarks) {
    try {
      cachedMarks = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "{}");
    } catch { return unavailableMarks; }
  }
  return cachedMarks ?? unavailableMarks;
}

function saveMarksMap(next: Record<string, BrowsePersonalMark>) {
  if (cachedMarks === null) throw Error("marks_unreadable");
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  cachedMarks = next;
  listeners.forEach((listener) => listener());
}

export function getCustomBrowseTags(): BrowseTagOption[] {
  if (!cachedCustomTags) {
    try {
      cachedCustomTags = JSON.parse(window.localStorage.getItem(CUSTOM_TAGS_KEY) ?? "[]");
    } catch { return []; }
  }
  return cachedCustomTags ?? [];
}

function saveTags(tags: BrowseTagOption[]) {
  if (cachedCustomTags === null) throw Error("tags_unreadable");
  window.localStorage.setItem(CUSTOM_TAGS_KEY, JSON.stringify(tags));
  cachedCustomTags = tags;
  cachedMarks = { ...loadMarksMap() };
  listeners.forEach((listener) => listener());
}

export function getAllBrowseTags(): BrowseTagOption[] {
  return [...DEFAULT_BROWSE_TAGS, ...getCustomBrowseTags()];
}

export function saveCustomTag(name: string, t: Translator, id?: string): BrowseTagOption | null {
  const customName = name.trim();
  const tags = getCustomBrowseTags();
  if (!customName || customName.length > 80 || (id && !tags.some(tag => tag.id === id))
    || getAllBrowseTags().some(tag => tag.id !== id && resolveBrowseTagLabel(tag, t).toLowerCase() === customName.toLowerCase())) return null;
  const created = { id: id ?? "custom:" + crypto.randomUUID(), customName, color: "#3b82f6" };
  saveTags(id ? tags.map(tag => tag.id === id ? { ...tag, customName } : tag) : [...tags, created]);
  return created;
}

export function deleteCustomTag(id: string) {
  const tags = getCustomBrowseTags();
  if (!tags.some(tag => tag.id === id)) return;
  const next = { ...loadMarksMap() };
  for (const [key, mark] of Object.entries(next)) {
    if (mark.tagIds.includes(id)) put(next, key, { ...mark, tagIds: mark.tagIds.filter(item => item !== id) });
  }
  saveMarksMap(next);
  saveTags(tags.filter(tag => tag.id !== id));
}

function put(map: Record<string, BrowsePersonalMark>, key: string, mark: BrowsePersonalMark) {
  if (!mark.starred && !mark.note && !mark.tagIds.length && !mark.alias) delete map[key];
  else map[key] = mark;
}

export function observeTargets(targets: MarkTarget[]) {
  const marks = loadMarksMap();
  const byKey = new Map(targets.map(target => [target.key, target.displayPath]));
  const paths = new Set(byKey.values());
  let next: typeof marks | undefined;
  for (const [key, mark] of Object.entries(marks)) {
    if (!mark.displayPath) continue;
    const path = byKey.get(key);
    if (path && (path !== mark.displayPath || mark.replaced)) {
      (next ??= { ...marks })[key] = { ...mark, displayPath: path, replaced: false };
    } else if (!path && paths.has(mark.displayPath) && !mark.replaced) {
      (next ??= { ...marks })[key] = { ...mark, replaced: true };
    }
  }
  if (next) saveMarksMap(next);
}

export function updateBrowseMarks(targets: MarkTarget[], updater: (current: BrowsePersonalMark) => Partial<BrowsePersonalMark>) {
  const map = { ...loadMarksMap() };
  for (const { key, displayPath } of targets) {
    const prev = map[key] ?? { starred: false, note: "", tagIds: [], updatedAt: 0 };
    const changes = updater(prev);
    if (changes.alias !== undefined) {
      const alias = changes.alias.trim();
      if (alias.length > 80 || /[\p{Cc}\u2028\u2029\u202a-\u202e\u2066-\u2069]/u.test(alias)) throw Error("invalid_alias");
      changes.alias = alias || undefined;
    }
    put(map, key, { ...prev, ...changes, displayPath, replaced: false, updatedAt: Date.now() });
  }
  saveMarksMap(map);
}

export function countBrowseMarksByTag(): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const mark of Object.values(loadMarksMap())) {
    for (const tagId of mark.tagIds) counts[tagId] = (counts[tagId] ?? 0) + 1;
  }
  return counts;
}

export function countStarredOrNotedBrowseMarks(): number {
  return Object.values(loadMarksMap()).filter((m) => m.starred || m.note.trim()).length;
}

export function resolveBrowseTagLabel(tag: BrowseTagOption, t: Translator): string {
  return tag.customName ?? (tag.labelKey ? t(tag.labelKey) : tag.id);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useBrowsePersonalMarksSnapshot() {
  return useSyncExternalStore(subscribe, loadMarksMap, loadMarksMap);
}
