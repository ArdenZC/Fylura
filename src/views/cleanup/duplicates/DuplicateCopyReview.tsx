import { displayPathWithoutNamespace, isPosixAbsolutePath } from "../../../utils/viewHelpers";
import { Eye, FolderOpen, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { tauriApi } from "../../../api/tauriApi";
import { useI18nContext, useNavigationContext, useRuntimeCapabilitiesContext } from "../../../contexts/AppContexts";
import type { DedupeGroup, DedupeGroupMember, FileLibraryDetail } from "../../../types/domain";
import { buttonGhost, buttonPrimary, buttonSubtle, cn, warningSurface } from "../../../utils/tw";
import { formatBytes, formatDate } from "../../../utils/format";
import { FileLibraryPreviewDialog } from "../../fileLibrary/context/FileLibraryInspector";

type Plan = { previewId: string; ticketId: string; keeper: DedupeGroupMember; copy: DedupeGroupMember };

function release(ids: string[]) {
  if (ids.length) void tauriApi.captureTransfer({ releaseIds: ids }).catch(() => undefined);
}

export function canReviewMember(member: DedupeGroupMember, members: DedupeGroupMember[]) {
  return member.identityStatus === "verified" && Boolean(member.physicalKey) && !member.isHardlinkAlias
    && !members.some((other) => other.fileId !== member.fileId && other.physicalKey === member.physicalKey);
}

// UI consistency only. Backend identity, revision and hash checks still
// apply at execution. Never resolve ".." or fold case on the user's behalf.
function reviewPath(value: string) {
  const posix = isPosixAbsolutePath(value);
  const path = posix ? value : value.replaceAll("\\", "/");
  if (path.includes("\0") || path.split("/").some(part => part === "." || part === "..")) return null;
  if (posix) return path;
  if (/^\/\/\?\/[a-z]:\//i.test(path)) return path.slice(4);
  if (/^\/\/\?\/UNC\/[^/]+\/[^/]+(?:\/|$)/i.test(path)) return "//" + path.slice(8);
  if (/^\/\/[?.]\//.test(path)) return null;
  return /^(?:[a-z]:\/|\/\/[^/]+\/[^/]+(?:\/|$))/i.test(path) ? path : null;
}

export function sameReviewSource(source: string, expected: string) {
  const actual = reviewPath(source);
  return actual !== null && actual === reviewPath(expected);
}

export function inReviewScope(source: string, rootPath?: string) {
  const path = reviewPath(source);
  if (!path) return false;
  if (rootPath === undefined) return true;
  const root = reviewPath(rootPath);
  if (!root || isPosixAbsolutePath(root) !== isPosixAbsolutePath(path)) return false;
  const prefix = root.replace(/\/+$/, "") + "/";
  return path.length > prefix.length && path.startsWith(prefix);
}

// The selected path is only a consistency check. Transfer owns the ticket, preview and operation.
export async function prepareDuplicateCopy(group: DedupeGroup, members: DedupeGroupMember[], keeper: DedupeGroupMember, copy: DedupeGroupMember, rootPath?: string): Promise<Plan> {
  if (group.status !== "active" || !group.fullHash || group.fullHashAlgorithm !== "blake3" || group.fullHashVersion !== 1
    || members.length !== group.memberCount || keeper.fileId === copy.fileId
    || [keeper, copy].some((member) => member.groupId !== group.id || !members.includes(member)
      || !inReviewScope(member.pathSnapshot, rootPath)
      || member.size !== group.sizeEach || !canReviewMember(member, members))) throw Error("duplicate_review_stale");
  const latest = await tauriApi.getDuplicateGroup(group.id);
  if (!latest || latest.status !== "active" || latest.revision !== group.revision
    || latest.lastBuiltRunId !== group.lastBuiltRunId || latest.fullHash !== group.fullHash) throw Error("duplicate_review_stale");
  const tickets = await tauriApi.captureTransfer({ refs: [{ kind: "managed", fileId: copy.fileId }] });
  try {
    const ticket = tickets[0];
    if (tickets.length !== 1 || !ticket || ticket.isDirectory) throw Error("duplicate_review_stale");
    // Trash preview validates a directory even though the backend chooses the trash target.
    if (!sameReviewSource(ticket.path, copy.pathSnapshot)) throw Error("duplicate_review_stale");
    const path = isPosixAbsolutePath(ticket.path) ? ticket.path : ticket.path.replaceAll("\\", "/");
    const destinationDirectory = path.slice(0, path.lastIndexOf("/") + 1);
    if (!destinationDirectory) throw Error("duplicate_review_stale");
    const plan = await tauriApi.previewTransfer({ action: "trash", ticketIds: [ticket.id], destinationDirectory });
    const row = plan.rows[0];
    const operation = row?.preview;
    if (!plan.id || plan.rows.length !== 1 || !row || row.ticketId !== ticket.id || row.skipped || row.error
      || !operation || operation.operation_type !== "move_to_trash" || operation.status !== "pending"
      || operation.is_executable !== true || !operation.requires_confirmation || operation.blocking_reason
      || !sameReviewSource(operation.source_path, copy.pathSnapshot)) throw Error("duplicate_review_stale");
    return { previewId: plan.id, ticketId: ticket.id, keeper, copy };
  } catch (error) {
    release(tickets.map((ticket) => ticket.id));
    throw error;
  }
}

export function DuplicateCopyReview({ group, members, onMoved, onReveal, locked, setLocked, rootPath }: {
  group: DedupeGroup;
  rootPath?: string;
  members: DedupeGroupMember[];
  onMoved: () => void;
  onReveal: (member: DedupeGroupMember) => void;
  locked: boolean;
  setLocked: (busy: boolean) => void;
}) {
  const { t, language } = useI18nContext();
  const { onError } = useNavigationContext();
  const { capabilities } = useRuntimeCapabilitiesContext();
  const en = language === "en";
  const [keeper, setKeeper] = useState<DedupeGroupMember | null>(null);
  const [detail, setDetail] = useState<FileLibraryDetail | null>(null);
  const [plan, setPlan] = useState<Plan | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const trigger = useRef<HTMLElement | null>(null);
  const generation = useRef(0);
  const pending = useRef<Plan | null>(null);
  const available = capabilities?.safeTrashAvailable && capabilities.fileMutationAvailable;
  const stale = en ? "Could not verify both copies. Scan again before moving a file." : "无法核实两份文件，请重新检测后再操作。";

  function discard() {
    if (pending.current) release([pending.current.ticketId]);
    pending.current = null;
    setPlan(null);
  }
  useEffect(() => () => {
    generation.current++;
    if (pending.current) release([pending.current.ticketId]);
  }, []);

  async function preview(member: DedupeGroupMember, target: HTMLElement) {
    trigger.current = target;
    const epoch = ++generation.current;
    try {
      const file = await tauriApi.getFileLibraryDetail(member.fileId);
      if (epoch !== generation.current) return;
      if (file.isStale || !sameReviewSource(file.path, member.pathSnapshot)) throw Error(stale);
      setDetail(file);
    } catch {
      if (epoch === generation.current) onError(stale);
    }
  }

  async function review(copy: DedupeGroupMember) {
    if (!keeper || !available || locked || busy) return;
    const epoch = ++generation.current;
    setError("");
    setBusy(true);
    setLocked(true);
    try {
      const next = await prepareDuplicateCopy(group, members, keeper, copy, rootPath);
      if (epoch !== generation.current) return release([next.ticketId]);
      pending.current = next;
      setPlan(next);
    } catch {
      setError(stale);
    } finally {
      setLocked(false);
      setBusy(false);
    }
  }

  async function confirm() {
    if (!plan || plan !== pending.current || !available || locked || busy) return;
    if (![plan.keeper, plan.copy].every(member => inReviewScope(member.pathSnapshot, rootPath))) {
      discard();
      setError(stale);
      return;
    }
    pending.current = null;
    setPlan(null);
    setBusy(true);
    setLocked(true);
    try {
      const result = await tauriApi.executeTransfer({ previewId: plan.previewId, confirmed: true }, {
        groupId: group.id, revision: group.revision, keepFileId: plan.keeper.fileId, copyFileId: plan.copy.fileId
      });
      const log = result.logs[0];
      if (result.logs.length !== 1 || log?.status !== "success" || log.operation_type !== "move_to_trash") {
        setError(log?.error_message?.includes("duplicate_review_stale") ? stale : t("storageCleanupExecutionFailed"));
        return;
      }
      onMoved();
    } catch (caught) {
      setError(String(caught).includes("duplicate_review_stale") ? stale : t("storageCleanupExecutionFailed"));
    } finally {
      release([plan.ticketId]);
      setBusy(false);
      setLocked(false);
    }
  }

  return <div className="grid min-w-0 gap-2 border-t border-[var(--zc-divider)] pt-2">
    <p className="text-xs text-[var(--zc-text-secondary)]">{en ? "Choose one file to keep. Review other copies one at a time." : "先选择要保留的文件，再逐一复核其他副本。"}</p>
    {members.map((member) => {
      const inScope = inReviewScope(member.pathSnapshot, rootPath);
      const eligible = inScope && canReviewMember(member, members);
      return <div key={member.fileId} className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--zc-radius-field)] bg-[var(--zc-surface)] p-2 text-xs">
        <label className="flex min-w-0 flex-1 items-center gap-2">
          <input type="radio" name={group.id} checked={keeper?.fileId === member.fileId}
            disabled={!eligible || locked || busy} onChange={() => { discard(); setKeeper(member); setError(""); }} />
          <span className="grid min-w-0 gap-1">
            <span className="break-all font-medium">{displayPathWithoutNamespace(member.pathSnapshot)}</span>
            <span className="text-[var(--zc-text-secondary)]">{formatBytes(member.size)} · {en ? "Modified" : "修改时间"} {member.modifiedNs == null ? "—" : formatDate(String(Math.trunc(member.modifiedNs / 1e6)), language)}</span>
            {!eligible ? <span>{!inScope ? (en ? "Outside selected folder · review only" : "所选目录以外，仅可查看") : member.isHardlinkAlias ? t("duplicateGroupsHardlinkAlias") : en ? "Shared or unknown identity · review only" : "文件身份共享或未知，仅可查看"}</span> : null}
          </span>
        </label>
        <div className="flex flex-wrap items-center gap-1">
          {keeper?.fileId === member.fileId ? <strong className="px-2 text-[var(--zc-text-primary)]">{en ? "Keep" : "保留"}</strong> : null}
          <button type="button" className={cn(buttonGhost, "min-h-8 px-2")} disabled={busy} onClick={(event) => void preview(member, event.currentTarget)}><Eye size={14} />{t("libraryPreview")}</button>
          <button type="button" className={cn(buttonGhost, "min-h-8 px-2")} onClick={() => onReveal(member)}><FolderOpen size={14} />{t("duplicateGroupsReveal")}</button>
          {keeper && member.fileId !== keeper.fileId && eligible ? <button type="button" className={cn(buttonSubtle, "min-h-8 px-2")} disabled={!available || locked || busy || !!plan} onClick={() => void review(member)}><Trash2 size={14} />{en ? "Review Safe Trash" : "预览移入安全回收站"}</button> : null}
        </div>
      </div>;
    })}
    {!available ? <p className="text-xs">{t("storageCleanupMutationUnavailable")}</p> : null}
    {error ? <div role="alert" className={cn(warningSurface, "break-all text-xs")}>{error}</div> : null}
    {busy ? <div role="status" className="text-xs">{en ? "Checking copies and operation…" : "正在核实副本和操作…"}</div> : null}
    {plan ? <div className={cn(warningSurface, "grid gap-2 break-all text-sm")} role="group" aria-label={en ? "Confirm Safe Trash" : "确认移入安全回收站"}>
      <strong>{en ? "Move to Safe Trash" : "移入安全回收站"} · {displayPathWithoutNamespace(plan.copy.pathSnapshot)}</strong>
      <span>{en ? "Keep" : "保留"} · {displayPathWithoutNamespace(plan.keeper.pathSnapshot)}</span>
      <span>{en ? "Both files will be hashed again. Safe Trash retains the file and does not free space immediately." : "执行前会重新核验两份文件的完整哈希。安全回收站仍保存文件，不会立即释放空间。"}</span>
      <div className="flex flex-wrap justify-end gap-2">
        <button type="button" className={cn(buttonSubtle, "px-3 py-2")} onClick={discard}>{t("cancel")}</button>
        <button type="button" disabled={!available || busy || locked} className={cn(buttonPrimary, "px-3 py-2")} onClick={() => void confirm()}>{en ? "Confirm move" : "确认移入"}</button>
      </div>
    </div> : null}
    <FileLibraryPreviewDialog file={detail} language={language} t={t} restoreFocus={() => trigger.current}
      onClose={() => setDetail(null)} onReveal={(fileId) => void tauriApi.revealFileLibraryEntry(fileId).catch((e) => onError(String(e)))} />
  </div>;
}
