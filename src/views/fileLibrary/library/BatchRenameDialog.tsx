import { useEffect, useMemo, useRef, useState } from "react";
import { ListOrdered, RefreshCw, SkipForward, Sparkles } from "lucide-react";
import { tauriApi } from "../../../api/tauriApi";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import type { FileLibrarySummary, OperationPreview } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { buttonPrimary, buttonSecondary, cn, inputSurface, raisedSurface } from "../../../utils/tw";
import { localizedStableError, readableError, displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import {
  BATCH_RENAME_LIMIT,
  collectExecutableBatchRenamePreviews,
  duplicateBatchRenameFileIds,
  renameDisplayKey,
  isCurrentExecutableBatchRenamePreview,
  keepBothCandidate,
  validateBatchRenameName,
} from "./batchRenameModel";

import { BatchRenameRulesEditor } from "./BatchRenameRulesEditor";
import { newRule, type RenameRule, type RenameSource } from "./batchRenameRules";
import { useBatchRenameDraft } from "./useBatchRenameDraft";

type Props = {
  files: (Pick<FileLibrarySummary, "id" | "name"> & RenameSource & { displayDirectory?: string })[];
  t: Translator;
  onClose: () => void;
  onPreview?: (previews: OperationPreview[]) => void;
  onContinue?: (rows: { fileId: string; name: string; preview: OperationPreview }[]) => void;
  getPreview?: (fileId: string, newName: string) => Promise<OperationPreview>;
  getPreviews?: (rows: { fileId: string; name: string }[]) => Promise<{
    previews: Record<string, OperationPreview>;
    errors?: Record<string, string>;
  }>;
  previewMatches?: (preview: OperationPreview | undefined, fileId: string, newName: string) => boolean;
  restoreFocus: () => HTMLElement | null;
};

const PREVIEW_CONCURRENCY = 6;

type BatchRenameErrorKey =
  | "libraryBatchRenameNameEmpty"
  | "libraryBatchRenameNameUnsafe"
  | "libraryBatchRenameNameUnchanged"
  | "renameOccupied" | "renameNoDate" | "libraryBatchRenameDuplicate";

function validationKey(error: "empty" | "unsafe" | "unchanged"): BatchRenameErrorKey {
  if (error === "empty") return "libraryBatchRenameNameEmpty";
  if (error === "unsafe") return "libraryBatchRenameNameUnsafe";
  return "libraryBatchRenameNameUnchanged";
}

export function BatchRenameDialog({ files, t, onClose, onPreview, onContinue, getPreview, getPreviews, previewMatches, restoreFocus }: Props) {
  const triggerRef = useRef<HTMLSelectElement | null>(null);
  const alive = useRef(true);
  const requestEpoch = useRef(0);
  const [rules, setRules] = useState(() => [newRule()]);
  const [history, setHistory] = useState<{ rules: RenameRule[]; overrides: Record<string, string>; skippedIds: Set<string> }[]>([]);
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [skippedIds, setSkippedIds] = useState<Set<string>>(() => new Set());
  const [previews, setPreviews] = useState<Record<string, OperationPreview>>({});
  const [previewErrors, setPreviewErrors] = useState<Record<string, string>>({});
  const [previewProgress, setPreviewProgress] = useState<{ processed: number; total: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      requestEpoch.current++;
    };
  }, []);

  const { names, failed, pending } = useBatchRenameDraft(files, rules);
  const templateError = !names;

  const rows = useMemo(() => {
    const sources = new Map<string, string | null>();
    for (const file of files) {
      const key = renameDisplayKey(file.displayDirectory, file.name);
      sources.set(key, sources.has(key) ? null : file.id);
    }
    const base = files.map((file, index) => {
      const draft = names?.[index];
      const name = overrides[file.id] ?? draft?.name ?? file.name;
      const generationError = overrides[file.id] === undefined ? draft?.error : undefined;
      const key = renameDisplayKey(file.displayDirectory, name);
      const occupied = sources.has(key) && sources.get(key) !== file.id;
      const validation = generationError ? null : validateBatchRenameName(file.name, name);
      return {
        file,
        name,
        localError: templateError ? null : generationError ?? (validation ? validationKey(validation) : occupied ? "renameOccupied" as const : null)
      };
    });
    const duplicates = duplicateBatchRenameFileIds(base.map((row) => ({
      fileId: row.file.id,
      displayDirectory: row.file.displayDirectory,
      name: row.name,
      hasLocalError: Boolean(row.localError)
    })), skippedIds);
    return base.map((row) => ({
      ...row,
      localError: row.localError ?? (duplicates.has(row.file.id) ? "libraryBatchRenameDuplicate" as const : null)
    }));
  }, [files, overrides, skippedIds, names, templateError]);

  const readyRows = rows.filter((row) => !skippedIds.has(row.file.id));
  const previewRows = readyRows.map((row) => ({ fileId: row.file.id, name: row.name, hasLocalError: Boolean(row.localError) }));
  const executableCount = readyRows.filter((row) => !row.localError
    && !previewErrors[row.file.id]
    && (previewMatches?.(previews[row.file.id], row.file.id, row.name)
      ?? isCurrentExecutableBatchRenamePreview(previews[row.file.id], row.file.id, row.name))).length;
  const executablePreviews = collectExecutableBatchRenamePreviews(previewRows, skippedIds, previews, previewErrors);
  const customReady = readyRows.length > 0 && readyRows.every((row) => !row.localError
    && !previewErrors[row.file.id]
    && (previewMatches?.(previews[row.file.id], row.file.id, row.name)
      ?? isCurrentExecutableBatchRenamePreview(previews[row.file.id], row.file.id, row.name)));
  const canContinue = !templateError && files.length <= BATCH_RENAME_LIMIT && (onContinue ? customReady : executablePreviews !== null);

  function invalidatePreviews() {
    requestEpoch.current++;
    setPreviews({});
    setPreviewErrors({});
    setPreviewProgress(null);
    setError("");
  }

  function remember() {
    setHistory(items => [...items.slice(-29), { rules, overrides, skippedIds }]);
  }

  function undo() {
    const previous = history.at(-1);
    if (!previous) return;
    setRules(previous.rules);
    setOverrides(previous.overrides);
    setSkippedIds(previous.skippedIds);
    setHistory(history.slice(0, -1));
    invalidatePreviews();
  }

  function changeRules(next: RenameRule[]) {
    remember();
    setRules(next);
    setOverrides({});
    invalidatePreviews();
  }

  function setRowName(fileId: string, value: string) {
    remember();
    setOverrides((current) => ({ ...current, [fileId]: value }));
    setPreviews((current) => { const next = { ...current }; delete next[fileId]; return next; });
    setPreviewErrors((current) => { const next = { ...current }; delete next[fileId]; return next; });
    setError("");
  }

  function toggleSkipped(fileId: string, checked: boolean) {
    remember();
    setSkippedIds((current) => {
      const next = new Set(current);
      if (checked) next.add(fileId); else next.delete(fileId);
      return next;
    });
    setPreviewErrors({});
    setPreviewProgress(null);
    setError("");
  }

  function describePreviewError(failure: unknown) {
    const message = readableError(failure);
    if (message.includes("manual_rename_name_unchanged")) return t("libraryRenameUnchanged");
    if (message.includes("manual_rename_source_read_only")) return t("libraryRenameReadOnly");
    if (message.includes("manual_rename_source_unavailable")) return t("libraryRenameUnavailable");
    return localizedStableError(failure, t);
  }

  async function generatePreviews() {
    if (busy || templateError || files.length > BATCH_RENAME_LIMIT || readyRows.length === 0) return;
    const epoch = ++requestEpoch.current;
    setBusy(true);
    setError("");
    setPreviewProgress({ processed: 0, total: readyRows.length });
    const nextPreviews: Record<string, OperationPreview> = {};
    const nextErrors: Record<string, string> = {};
    const validRows = readyRows.filter((row) => {
      if (!row.localError) return true;
      nextErrors[row.file.id] = t(row.localError);
      return false;
    });
    let processed = 0;
    const markProcessed = () => {
      processed++;
      if (alive.current && requestEpoch.current === epoch && (processed % 10 === 0 || processed === readyRows.length)) {
        setPreviewProgress({ processed, total: readyRows.length });
      }
    };
    try {
      if (getPreviews) {
        if (validRows.length > 0) {
          const batch = await getPreviews(validRows.map((row) => ({ fileId: row.file.id, name: row.name })));
          for (const row of validRows) {
            const preview = batch.previews[row.file.id];
            if (preview) nextPreviews[row.file.id] = preview;
            else nextErrors[row.file.id] = batch.errors?.[row.file.id]
              ? describePreviewError(batch.errors[row.file.id])
              : localizedStableError(new Error("transfer_preview_incomplete"), t);
          }
        }
        processed = readyRows.length;
        if (alive.current && requestEpoch.current === epoch) setPreviewProgress({ processed, total: readyRows.length });
      } else {
        let cursor = 0;
        const worker = async () => {
          while (cursor < readyRows.length && alive.current && requestEpoch.current === epoch) {
            const row = readyRows[cursor++];
            if (!row) continue;
            if (row.localError) { markProcessed(); continue; }
            try {
              nextPreviews[row.file.id] = await (getPreview ?? tauriApi.getManualRenameOperationPreview.bind(tauriApi))(row.file.id, row.name);
            } catch (failure) {
              nextErrors[row.file.id] = describePreviewError(failure);
            }
            markProcessed();
          }
        };
        await Promise.all(Array.from({ length: Math.min(PREVIEW_CONCURRENCY, readyRows.length) }, () => worker()));
      }
      if (alive.current && requestEpoch.current === epoch) {
        setPreviews(nextPreviews);
        setPreviewErrors(nextErrors);
      }
    } catch (failure) {
      if (alive.current && requestEpoch.current === epoch) {
        if (getPreviews) {
          const message = describePreviewError(failure);
          validRows.forEach((row) => { nextErrors[row.file.id] = message; });
          setPreviews(nextPreviews);
          setPreviewErrors(nextErrors);
        } else setError(localizedStableError(failure, t));
      }
    } finally {
      if (alive.current && requestEpoch.current === epoch) {
        setPreviewProgress(null);
        setBusy(false);
      }
    }
  }

  async function keepBoth(fileId: string, initialName: string) {
    if (busy) return;
    const epoch = ++requestEpoch.current;
    setBusy(true);
    setError("");
    setPreviewProgress(null);
    const parent = rows.find(row => row.file.id === fileId)?.file.displayDirectory;
    const reserved = new Set(rows.flatMap(row => [
      renameDisplayKey(row.file.displayDirectory, row.file.name),
      ...(!skippedIds.has(row.file.id) && row.file.id !== fileId ? [renameDisplayKey(row.file.displayDirectory, row.name)] : [])
    ]));
    try {
      for (let ordinal = 2; ordinal <= 101; ordinal++) {
        if (!alive.current || requestEpoch.current !== epoch) return;
        const candidate = keepBothCandidate(initialName, ordinal);
        if (reserved.has(renameDisplayKey(parent, candidate))) continue;
        const preview = await (getPreview ?? tauriApi.getManualRenameOperationPreview.bind(tauriApi))(fileId, candidate);
        if (previewMatches?.(preview, fileId, candidate) ?? isCurrentExecutableBatchRenamePreview(preview, fileId, candidate)) {
          if (alive.current && requestEpoch.current === epoch) {
            remember();
            setOverrides((current) => ({ ...current, [fileId]: candidate }));
            setPreviews((current) => ({ ...current, [fileId]: preview }));
            setPreviewErrors((current) => { const next = { ...current }; delete next[fileId]; return next; });
          }
          return;
        }
      }
      if (alive.current && requestEpoch.current === epoch) setError(t("libraryBatchRenameKeepBothUnavailable"));
    } catch (failure) {
      if (alive.current && requestEpoch.current === epoch) setError(describePreviewError(failure));
    } finally {
      if (alive.current && requestEpoch.current === epoch) {
        setPreviewProgress(null);
        setBusy(false);
      }
    }
  }

  function continueToOperationPreview() {
    if (busy || !canContinue) return;
    requestEpoch.current++;
    if (onContinue) {
      const rows = readyRows.map((row) => ({ fileId: row.file.id, name: row.name, preview: previews[row.file.id]! }));
      onContinue(rows);
    } else if (executablePreviews !== null) {
      onPreview?.(executablePreviews);
    }
  }

  const statusFor = (fileId: string, name: string, localError: BatchRenameErrorKey | null) => {
    if (skippedIds.has(fileId)) return t("libraryBatchRenameSkipped");
    if (localError) return t(localError);
    if (previewErrors[fileId]) return previewErrors[fileId];
    const preview = previews[fileId];
    if (!preview) return t("libraryBatchRenameNotPreviewed");
    if (!(previewMatches?.(preview, fileId, name)
      ?? isCurrentExecutableBatchRenamePreview(preview, fileId, name))) return t("libraryBatchRenameBlocked");
    return t("libraryBatchRenameReady");
  };

  return <ModalPortal initialFocusRef={triggerRef} restoreFocus={restoreFocus} onEscape={onClose}>
    <div className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-[var(--zc-overlay)] p-3 sm:p-5">
      <section className={cn(raisedSurface, "grid max-h-[min(92vh,900px)] w-full max-w-5xl grid-cols-[minmax(0,1fr)] grid-rows-[auto_auto_minmax(154px,1fr)_auto] gap-4 overflow-auto p-4 sm:p-5")} role="dialog" aria-modal="true" aria-labelledby="batch-rename-title" aria-busy={busy}>
        <header className="grid gap-1">
          <h2 id="batch-rename-title" className="flex items-center gap-2 text-lg font-semibold"><ListOrdered size={19}/>{t("libraryBatchRenameTitle")}</h2>
          <p className="text-sm text-[var(--zc-text-secondary)]">{t("libraryBatchRenameDescription").replace("{count}", String(files.length))}</p>
          {files.length > BATCH_RENAME_LIMIT ? <p role="alert" className="text-sm text-[var(--zc-danger-text)]">{t("libraryBatchRenameLimit").replace("{limit}", String(BATCH_RENAME_LIMIT))}</p> : null}
        </header>

        <div className="max-h-[42vh] min-w-0 overflow-auto sm:max-h-[35vh]">
          <BatchRenameRulesEditor t={t} rules={rules} change={changeRules} undo={history.length ? undo : undefined}
            disabled={busy} initialFocus={triggerRef}/>
          {pending && <p role="status">{t("loading")}</p>}
          {failed && <p role="alert" className="text-[var(--zc-danger-text)]">{t("renameTimeout")}</p>}
        </div>

        <div className="min-h-0 overflow-auto rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)]" aria-label={t("libraryBatchRenameRows")}>
          <div className="hidden min-w-[720px] sm:grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(160px,0.8fr)_auto] gap-2 border-b border-[var(--zc-divider)] bg-[var(--zc-neutral-soft)] px-3 py-2 text-xs font-semibold text-[var(--zc-text-secondary)]">
            <span>{t("libraryBatchRenameSource")}</span><span>{t("libraryBatchRenameTarget")}</span><span>{t("libraryBatchRenameStatus")}</span><span>{t("libraryBatchRenameSkip")}</span>
          </div>
          <ul className="grid sm:min-w-[720px] divide-y divide-[var(--zc-divider)]">
            {rows.map((row) => {
              const preview = previews[row.file.id];
              const rowError = previewErrors[row.file.id];
              const isBlocked = Boolean(preview && !(previewMatches?.(preview, row.file.id, row.name)
                ?? isCurrentExecutableBatchRenamePreview(preview, row.file.id, row.name)));
              return <li key={row.file.id} className="grid min-w-0 grid-cols-[minmax(0,1fr)] sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(160px,0.8fr)_auto] items-center gap-2 px-3 py-2" data-batch-rename-status={skippedIds.has(row.file.id) ? "skipped" : isBlocked ? "blocked" : preview ? "ready" : "pending"}>
                <span className="min-w-0 break-all text-sm" title={row.file.name}>{row.file.name}</span>
                <input className={cn(inputSurface, "min-w-0")} value={row.name} disabled={busy} aria-label={`${t("libraryBatchRenameTarget")}: ${row.file.name}`} aria-invalid={Boolean(row.localError || rowError || isBlocked)} onChange={(event) => setRowName(row.file.id, event.target.value)}/>
                <div className="grid min-w-0 gap-1 text-xs"><span className={cn("break-words", row.localError || rowError || isBlocked ? "text-[var(--zc-danger-text)]" : "text-[var(--zc-text-secondary)]")}>{statusFor(row.file.id, row.name, row.localError)}</span>{isBlocked && preview?.target_path ? <span className="break-all" title={displayPathWithoutNamespace(preview.target_path)}>{displayPathWithoutNamespace(preview.target_path)}</span> : null}
                  {isBlocked && preview?.blocking_reason === "manual_file_target_exists" && !skippedIds.has(row.file.id) ? <button type="button" className="justify-self-start text-[var(--zc-primary)] underline" disabled={busy} onClick={() => void keepBoth(row.file.id, row.name)}><Sparkles size={12} className="mr-1 inline"/>{t("libraryBatchRenameKeepBoth")}</button> : null}
                </div>
                <label className="flex items-center gap-1 text-xs"><input type="checkbox" checked={skippedIds.has(row.file.id)} disabled={busy} aria-label={`${t("libraryBatchRenameSkip")}: ${row.file.name}`} onChange={(event) => toggleSkipped(row.file.id, event.target.checked)}/>{t("libraryBatchRenameSkip")}</label>
              </li>;
            })}
          </ul>
        </div>

        <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--zc-divider)] pt-3">
          <div className="grid min-w-0 gap-1">
            {error ? <p role="alert" className="break-words text-sm text-[var(--zc-danger-text)]">{error}</p> : null}
            <p className="text-xs text-[var(--zc-text-secondary)]" role="status">{previewProgress ? `${t("libraryBatchRenameProgress")} ${previewProgress.processed}/${previewProgress.total} · ` : ""}{t("libraryBatchRenameSummary").replace("{ready}", String(executableCount)).replace("{total}", String(files.length)).replace("{skipped}", String(skippedIds.size))}</p>
          </div>
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className={buttonSecondary} onClick={onClose}>{t("cancel")}</button>
            <button type="button" className={buttonSecondary} disabled={busy || Boolean(templateError) || files.length > BATCH_RENAME_LIMIT || readyRows.length === 0} onClick={() => void generatePreviews()}><RefreshCw size={14}/>{busy ? t("loading") : t("libraryBatchRenameReview")}</button>
            <button type="button" className={buttonPrimary} disabled={busy || !canContinue} onClick={continueToOperationPreview}><SkipForward size={14}/>{t("libraryBatchRenameContinue")}</button>
          </div>
        </footer>
      </section>
    </div>
  </ModalPortal>;
}
