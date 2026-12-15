import { useEffect, useState } from "react";
import { browseMarkKeys } from "../../../api/fileWorkspaceApi";
import type { BrowseEntryRef } from "../../../types/fileWorkspace";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { observeTargets, type MarkTarget } from "./browsePersonalMarksStore";

interface Candidate { ref: BrowseEntryRef; path: string }
async function resolveTargets(entries: Candidate[]) {
  const keys = await browseMarkKeys(entries.map(entry => entry.ref));
  if (keys.length !== entries.length) throw Error("invalid_mark_keys");
  return keys.map((key, i) => key ? { key: "object:v1:" + key, displayPath: entries[i].path } : null);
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
      void resolveTargets(JSON.parse(signature)).then(targets => {
        if (!active) return;
        observeTargets(targets.filter((item): item is MarkTarget => !!item));
        setResult({ signature, targets });
      }).catch(() => { if (active) setResult({ signature, targets: [] }); });
    }, 60);
    return () => { active = false; window.clearTimeout(timer); };
  }, [signature]);
  return signature === result?.signature ? result.targets : undefined;
}
