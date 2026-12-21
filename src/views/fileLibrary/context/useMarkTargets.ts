import { useEffect, useMemo, useState } from "react";
import { browseMarkKeys } from "../../../api/fileWorkspaceApi";
import type { BrowseEntryRef } from "../../../types/fileWorkspace";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { observeTargets, useBrowsePersonalMarksSnapshot, type MarkTarget } from "./browsePersonalMarksStore";

interface Candidate { ref: BrowseEntryRef; path: string }
async function resolveTargets(entries: Candidate[], active: () => boolean) {
  const result: (MarkTarget | null)[] = [];
  for (let i = 0; active() && i < entries.length; i += 128) {
    const batch = entries.slice(i, i + 128);
    const keys = await browseMarkKeys(batch.map(entry => entry.ref));
    if (keys.length !== batch.length) throw Error("invalid_mark_keys");
    result.push(...keys.map((key, index) => key ? { key: "object:v1:" + key, displayPath: batch[index].path } : null));
  }
  return result;
}

// Every response belongs to this exact set of session refs, never the
// previous selection. Batches commit only if every file has an identity.
export function useMarkTargets(entries: readonly BrowsePresentationEntry[]) {
  const signature = JSON.stringify(entries.map(entry => ({ ref: entry.entryRef, path: entry.displayPath || entry.displayName })));
  const [result, setResult] = useState<{ signature: string; targets: (MarkTarget | null)[] }>();
  useEffect(() => {
    if (signature === "[]") return;
    let active = true;
    const timer = window.setTimeout(() => {
      void resolveTargets(JSON.parse(signature), () => active).then(targets => {
        if (!active) return;
        observeTargets(targets.filter((item): item is MarkTarget => !!item));
        setResult({ signature, targets });
      }).catch(() => { if (active) setResult({ signature, targets: [] }); });
    }, 60);
    return () => { active = false; window.clearTimeout(timer); };
  }, [signature]);
  return signature === result?.signature ? result.targets : undefined;
}

/** Grid and column views resolve only rendered files. No path-based fallback. */
export function useVisibleAliases(entries: readonly BrowsePresentationEntry[]) {
  const marks = useBrowsePersonalMarksSnapshot();
  const hasAliases = useMemo(() => Object.values(marks).some(mark => mark.alias), [marks]);
  const files = hasAliases
    ? entries.filter(entry => entry.entryKind === "file") : [];
  const targets = useMarkTargets(files);
  const aliases = new Map<string, string>();
  files.forEach((entry, i) => {
    const key = targets?.[i]?.key;
    const alias = key && marks[key]?.alias;
    if (alias) aliases.set(entry.renderKey, alias);
  });
  return aliases;
}
