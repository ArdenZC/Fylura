import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { ChevronDown, LoaderCircle, Play, RefreshCw, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { tauriApi, type ScanRootDto } from "../../../api/tauriApi";
import { useI18nContext, useNavigationContext } from "../../../contexts/AppContexts";
import { useScanManagerStore } from "../../../store/useScanManagerStore";
import { useDedupeStore } from "../../../store/useDedupeStore";
import type { DedupeGroupMember } from "../../../types/domain";
import { buttonGhost, buttonSubtle, cn, buttonPrimary, raisedSurface, successSurface, warningSurface } from "../../../utils/tw";
import { DuplicateCopyReview } from "./DuplicateCopyReview";
import { quietText } from "../../shared/ui";

function formatBytes(value: number) {
  if (value < 1024) return `${value} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let amount = value;
  let index = -1;
  do {
    amount /= 1024;
    index += 1;
  } while (amount >= 1024 && index < units.length - 1);
  return `${amount.toFixed(amount >= 10 ? 0 : 1)} ${units[index]}`;
}

export function DuplicateGroupsPanel() {
  const { t, language } = useI18nContext();
  const en = language === "en";
  const { onError, setView } = useNavigationContext();
  const activeRun = useDedupeStore((state) => state.activeRun);
  const recentRuns = useDedupeStore((state) => state.recentRuns);
  const groups = useDedupeStore((state) => state.groups);
  const groupsHasMore = useDedupeStore((state) => state.groupsHasMore);
  const isHydrating = useDedupeStore((state) => state.isHydrating);
  const isLoadingGroups = useDedupeStore((state) => state.isLoadingGroups);
  const error = useDedupeStore((state) => state.error);
  const hydrate = useDedupeStore((state) => state.hydrate);
  const start = useDedupeStore((state) => state.start);
  const cancel = useDedupeStore((state) => state.cancel);
  const retry = useDedupeStore((state) => state.retry);
  const loadGroups = useDedupeStore((state) => state.loadGroups);
  const [expandedGroupId, setExpandedGroupId] = useState<string | null>(null);
  const [members, setMembers] = useState<DedupeGroupMember[] | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [locked, setLocked] = useState(false);
  const [roots, setRoots] = useState<ScanRootDto[]>([]);
  const [scopeError, setScopeError] = useState<string | null>(null);
  const [rootId, setRootId] = useState("");
  const [moved, setMoved] = useState(false);
  const epoch = useRef(0);
  const latestTerminalRun = recentRuns.find((run) => !["queued", "running", "cancelling"].includes(run.status));
  const selectedRoot = roots.find((root) => root.id === rootId);
  const scanning = useScanManagerStore((state) => state.isScanning);
  const canStart = !scanning && !activeRun && !locked && (!rootId || !!selectedRoot);

  useEffect(() => {
    let mounted = true;
    void hydrate();
    void tauriApi.listScanRoots().then((items) => {
      if (!mounted) return;
      setScopeError(null);
      setRoots(items.filter((root) => root.enabled && root.sourceKind === "file_library"));
    }).catch((reason) => { if (mounted) setScopeError(String(reason)); });
    return () => { mounted = false; };
  }, [hydrate]);

  useEffect(() => {
    epoch.current++;
    setExpandedGroupId(null);
    setMembers(null);
    void loadGroups(true, rootId || undefined);
  }, [rootId, latestTerminalRun?.id, latestTerminalRun?.revision, loadGroups]);

  async function runAction(action: string, callback: () => Promise<unknown>) {
    setBusyAction(action);
    try {
      await callback();
      setMoved(false);
    } catch (caught) {
      onError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusyAction(null);
    }
  }

  async function toggleGroup(groupId: string) {
    const request = ++epoch.current;
    setMembers(null);
    if (expandedGroupId === groupId) {
      setExpandedGroupId(null);
      return;
    }
    setExpandedGroupId(groupId);
    try {
      const next = await tauriApi.listDuplicateGroupMembers(groupId);
      if (request === epoch.current) setMembers(next);
    } catch (caught) {
      if (request !== epoch.current) return;
      setExpandedGroupId(null);
      onError(caught instanceof Error ? caught.message : String(caught));
    }
  }

  function onMoved() {
    setMoved(true);
    setExpandedGroupId(null);
    setMembers(null);
    void loadGroups(true, rootId || undefined);
  }

  return (
    <section className={cn(raisedSurface, "grid shrink-0 gap-3 p-4")} aria-labelledby="duplicate-groups-title">
      {scanning && busyAction === "add" ? <button type="button" className={cn(buttonSubtle, "justify-self-start min-h-9 px-3 text-xs")}
        onClick={() => void useScanManagerStore.getState().cancelScan()}>
        {en ? "Cancel folder scan" : "取消文件夹扫描"}
      </button> : <button type="button" className={cn(buttonSubtle, "justify-self-start min-h-9 px-3 text-xs")}
        disabled={scanning || locked || !!activeRun || !!busyAction}
        onClick={() => void runAction("add", async () => {
          const previous = useScanManagerStore.getState().scanSession?.id;
          await useScanManagerStore.getState().handleChooseFolders();
          const session = useScanManagerStore.getState().scanSession;
          if (!session || session.id === previous || session.status !== "completed") return;
          const requested = session.roots[0];
          const folders = await tauriApi.listScanRoots();
          const enabled = folders.filter((item) => item.enabled && item.sourceKind === "file_library");
          setRoots(enabled);
          setScopeError(null);
          const folder = enabled.find((item) => item.id === requested?.effectiveRootId && item.normalizedPath === requested.normalizedRequestedPath);
          if (folder) setRootId(folder.id);
          else setScopeError(en ? "Choose an added folder to review the results." : "请选择已添加的文件夹来复核结果。");
          await hydrate();
        })}>
        {en ? "Choose a folder to add to the library and scan" : "选择文件夹，添加至文件库并扫描"}
      </button>}
      <label className="grid min-w-0 gap-1 text-xs">
        {en ? "Detection scope" : "检测范围"}
        <select className={cn(buttonSubtle, "min-h-9 min-w-0 max-w-full px-2")} value={rootId} disabled={scanning || locked || !!activeRun || !!busyAction}
          onChange={(event) => { setRootId(event.target.value); setScopeError(null); }}>
          <option value="">{en ? "All library folders" : "文件库中的所有文件夹"}</option>
          {roots.map((root) => <option key={root.id} value={root.id}>{displayPathWithoutNamespace(root.normalizedPath)}</option>)}
        </select>
      </label>
      {rootId ? <div className="grid gap-1">
        <p className={quietText}>{en
          ? "Checking one folder counts matches. To refresh the groups below, scan all folders you’ve added. The results stay filtered to this folder."
          : "单独检测只统计匹配数量。要更新下方可复核的分组，请扫描全部已添加的文件夹。结果仍按当前文件夹筛选。"}</p>
        <button type="button" className={cn(buttonSubtle, "justify-self-start min-h-9 px-3 py-1.5 text-xs")}
          disabled={!canStart || busyAction !== null} onClick={() => void runAction("refresh", () => start())}>
          <RefreshCw size={14} />{en ? "Scan all added folders for review" : "扫描所有已添加的文件夹以供复核"}
        </button>
      </div> : null}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="duplicate-groups-title" className="m-0 text-base font-semibold text-[var(--zc-text-primary)]">{t("duplicateGroupsTitle")}</h2>
          <p className="mt-1 max-w-3xl text-sm leading-6 text-[var(--zc-text-secondary)]">{t("duplicateGroupsDescription")}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {activeRun ? <button type="button" className={cn(buttonSubtle, "min-h-9 px-3 py-1.5 text-xs")} disabled={locked || busyAction !== null} onClick={() => void runAction("cancel", () => cancel(activeRun.id))}><Square size={14} />{t("duplicateGroupsCancel")}</button> : null}
          {!activeRun ? <button type="button" className={cn(buttonPrimary, "min-h-9 px-3 py-1.5 text-xs")} disabled={!canStart || busyAction !== null} onClick={() => void runAction("start", () => start(rootId ? { scope: { kind: "explicitEnabledScanRoots", rootIds: [rootId] } } : undefined))}><Play size={14} />{t("duplicateGroupsStart")}</button> : null}
          {!activeRun && !rootId && latestTerminalRun?.publicationMode === "authoritative" && ["failed", "interrupted", "cancelled", "completed_with_warnings"].includes(latestTerminalRun.status) ? <button type="button" className={cn(buttonGhost, "min-h-9 px-3 py-1.5 text-xs")} disabled={locked || scanning || busyAction !== null} onClick={() => void runAction("retry", () => retry(latestTerminalRun.id))}><RefreshCw size={14} />{t("duplicateGroupsRetry")}</button> : null}
        </div>
      </div>

      <p className={quietText}>{t("duplicateGroupsReadOnlyHint")}</p>
      <p className={quietText}>{t("duplicateGroupsEmptyFilesNote")}</p>
      {moved ? <div role="status" className={cn(successSurface, "grid gap-1 text-sm")}>
        {en ? "Moved to Safe Trash. Rescan all library folders to refresh groups." : "已移入安全回收站。请重新扫描文件库中的所有文件夹以刷新分组。"}
        <div className="flex flex-wrap gap-2">
          <button className={buttonGhost} onClick={() => setView("safe_trash")}>{t("openSafeTrash")}</button>
          <button className={buttonGhost} onClick={() => setView("restore")}>{t("storageCleanupExecutionHistory")}</button>
        </div>
      </div> : null}
      {scopeError ? <div className={cn(warningSurface, "text-sm")} role="alert">{scopeError}</div> : null}
      {error ? <div className={cn(warningSurface, "text-sm")} role="alert">{error}</div> : null}
      {activeRun ? <div className={cn(successSurface, "grid gap-1 text-sm")} aria-live="polite">
        <span>{t("duplicateGroupsRunStatus").replace("{status}", activeRun.status).replace("{phase}", activeRun.phase)}</span>
        <span>{t("duplicateGroupsProgress").replace("{processed}", String(activeRun.processedFiles)).replace("{total}", String(activeRun.candidateFiles))}</span>
        <span>{t("duplicateGroupsBytes").replace("{processed}", formatBytes(activeRun.processedBytes)).replace("{total}", formatBytes(activeRun.totalBytes))}</span>
      </div> : latestTerminalRun ? <div className={cn(successSurface, "text-sm")} aria-live="polite">{t("duplicateGroupsLatestRun").replace("{status}", latestTerminalRun.status).replace("{phase}", latestTerminalRun.phase)}</div> : null}

      {latestTerminalRun?.publicationMode === "diagnostic" ? <p className={quietText}>
        {en ? "Last folder check" : "最近一次目录检测"} · {latestTerminalRun.processedFiles} {en ? "files checked" : "个文件已检测"} · {latestTerminalRun.duplicateGroups} {en ? "groups found" : "组重复文件"}
      </p> : null}
      <div className="grid min-w-0 gap-2" aria-busy={isHydrating || isLoadingGroups}>
        {isHydrating || isLoadingGroups ? <div className="flex items-center gap-2 text-sm text-[var(--zc-text-secondary)]"><LoaderCircle size={15} className="animate-spin" />{t("duplicateGroupsLoading")}</div> : null}
        {!isHydrating && !isLoadingGroups && groups.length === 0 ? <p className={quietText}>{t("duplicateGroupsEmpty")}</p> : null}
        {groups.map((group) => {
          const expanded = expandedGroupId === group.id;

          return <div key={group.id} className="grid gap-2 rounded-[var(--zc-radius-field)] border border-[var(--zc-border)] bg-[var(--zc-surface-subtle)] p-3">
            <button type="button" className="flex min-w-0 items-start justify-between gap-3 text-left" disabled={locked} aria-expanded={expanded} onClick={() => void toggleGroup(group.id)}>
              <span className="min-w-0">
                <span className="block truncate text-sm font-medium text-[var(--zc-text-primary)]">{group.representativePaths[0] ? displayPathWithoutNamespace(group.representativePaths[0]) : group.fullHash}</span>
                <span className="mt-1 block text-xs text-[var(--zc-text-secondary)]">{t("duplicateGroupsSummary").replace("{groups}", "1").replace("{members}", String(group.memberCount)).replace("{bytes}", formatBytes(group.potentialReclaimableBytes))}</span>
              </span>
              <ChevronDown size={16} className={cn("shrink-0 transition-transform", expanded && "rotate-180")} aria-hidden="true" />
            </button>
            {expanded && !members ? <span role="status">{t("duplicateGroupsLoading")}</span> : null}
            {expanded && members ? <DuplicateCopyReview key={group.id + group.revision} group={group} members={members}
              locked={locked || scanning || !!activeRun || !!busyAction || moved} setLocked={setLocked} onMoved={onMoved}
              rootPath={rootId ? selectedRoot?.normalizedPath ?? "" : undefined}
              onReveal={(member) => void tauriApi.revealFileLibraryEntry(member.fileId).catch((reason) => onError(String(reason)))} /> : null}
          </div>;
        })}
        {groupsHasMore && groups.length > 0 ? <button type="button" className={cn(buttonGhost, "justify-self-start px-2 py-1 text-xs")} disabled={isLoadingGroups} onClick={() => void loadGroups(false, rootId || undefined)}>{t("duplicateGroupsMore")}</button> : null}
      </div>
    </section>
  );
}
