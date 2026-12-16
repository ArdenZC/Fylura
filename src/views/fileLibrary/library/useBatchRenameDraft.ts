import { useEffect, useMemo, useState } from "react";
import { renamePages, ruleError, type RenameRule, type RenameSource, type applyRules } from "./batchRenameRules";

// Regexes can backtrack indefinitely. Terminate their worker on edits, close or timeout.
export function useBatchRenameDraft(files: RenameSource[], rules: RenameRule[]) {
  const input = useMemo(() => ({
    files: files.map(({ name, isDirectory, modifiedAt, createdAt }) => ({ name, isDirectory, modifiedAt, createdAt })),
    rules
  }), [files, rules]);
  const invalid = rules.some(ruleError);
  const asyncDraft = !invalid && rules.some(rule => rule.mode === "regex");
  const [result, setResult] = useState<{ input: typeof input; names?: ReturnType<typeof applyRules>[] }>();
  useEffect(() => {
    if (!asyncDraft) return;
    let worker: Worker | undefined;
    let timeout: number;
    let active = true;
    function stop() {
      active = false;
      worker?.terminate();
      window.clearTimeout(timeout);
    }
    function finish(names?: ReturnType<typeof applyRules>[]) {
      if (!active) return;
      stop();
      setResult({ input, names });
    }
    const delay = window.setTimeout(() => {
      try {
        worker = new Worker(new URL("./batchRename.worker.ts", import.meta.url), { type: "module" });
        worker.onmessage = event => finish(event.data);
        worker.onerror = () => finish();
        timeout = window.setTimeout(() => finish(), 2000);
        worker.postMessage(input);
      } catch { finish(); }
    }, 150);
    return () => { window.clearTimeout(delay); stop(); };
  }, [asyncDraft, input]);
  const syncNames = useMemo(() => invalid || asyncDraft ? undefined
    : Array.from(renamePages(input.files, input.rules)).flat(), [input, invalid, asyncDraft]);
  const names = asyncDraft ? result?.input === input ? result.names : undefined : syncNames;
  return { names, failed: asyncDraft && result?.input === input && !names, pending: asyncDraft && result?.input !== input };
}
