import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { fileManagementApi as api, type TreeSyncProgress, type TreeSyncScan } from "../../../api/fileManagementApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { executeSteps, planSteps, type Direction, type Step } from "./treeSyncModel";

type Props = {
  sources: [BrowseSourceOwner, BrowseSourceOwner];
  ready: boolean;
  locked: boolean;
  onBusy: (busy: boolean) => void;
};
const PAGE = 30;
const labels = {
  first: ["首次观察", "First observation"], changedLeft: ["左侧更改", "Left changed"],
  changedRight: ["右侧更改", "Right changed"], deletedLeft: ["左侧删除", "Left deleted"],
  deletedRight: ["右侧删除", "Right deleted"], both: ["双方更改", "Both changed"],
  conflict: ["类型冲突", "Type conflict"], deleteConflict: ["删除与修改冲突", "Deletion versus change"],
  unknown: ["未知", "Unknown"], copy: ["复制", "Copy"], copy_replace: ["覆盖", "Replace"],
  move_to_trash: ["安全回收", "Safe Trash"], create_directory: ["创建目录", "Create folder"],
};
const progressLabels = {
  enumerating: ["正在枚举", "Enumerating"],
  hashing: ["正在核验内容", "Checking content"],
  revalidating: ["正在复核身份", "Revalidating identities"],
};
const dispose = (id: string) => api.disposeTree(id).catch(() => undefined);

export function TreeSync({ sources, ready, locked, onBusy }: Props) {
  const zh = useI18nContext().language === "zh";
  const [scope, setScope] = useState<TreeSyncScan>();
  const [pending, setPending] = useState<TreeSyncProgress>();
  const items = scope?.items;
  const [direction, setDirection] = useState<Direction>("both");
  const [overwrite, setOverwrite] = useState(false);
  const [mirror, setMirror] = useState(false);
  const [excluded, setExcluded] = useState(new Set<string>());
  const [page, setPage] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [progress, setProgress] = useState(0);
  const [result, setResult] = useState<Awaited<ReturnType<typeof executeSteps>>>();
  const current = useRef("");
  const executing = useRef(false);
  const stop = useRef(false);
  const steps = useMemo(() => planSteps(items ?? [], direction, overwrite, mirror, excluded),
    [items, direction, overwrite, mirror, excluded]);
  const selected = useMemo(() => result ? [...result.retry, ...result.remaining] : [...steps.values()], [result, steps]);
  const blocked = locked || busy;
  useLayoutEffect(() => () => {
    stop.current = true;
    if (current.current && !executing.current) void dispose(current.current);
    current.current = "";
    onBusy(false);
  }, [onBusy]);
  function clear() {
    if (current.current) void dispose(current.current);
    current.current = "";
    setPending(undefined); setScope(undefined); setResult(undefined); setError(""); setConfirm(false);
    setMirror(false); setOverwrite(false); setExcluded(new Set()); setPage(0);
    setBusy(false); onBusy(false);
  }
  async function scan() {
    const id = pending ? current.current : crypto.randomUUID();
    current.current = id;
    setError(""); setBusy(true); onBusy(true);
    const root = (source: BrowseSourceOwner) => ({ sessionId: source.sessionId!, pathRef: source.currentPathRef! });
    try {
      const rows = pending ? await api.resumeTree(id, pending.cursor)
        : await api.scanTree(id, [root(sources[0]), root(sources[1])]);
      if (current.current !== id) void dispose(id);
      else if ("cursor" in rows) setPending(rows);
      else { setPending(undefined); setScope(rows); }
    } catch (reason) {
      if (current.current === id) { setPending(undefined); setError(String(reason)); }
      void dispose(id);
    } finally {
      if (current.current === id) { setBusy(false); onBusy(false); }
    }
  }
  async function submit(batch: Step[]) {
    const id = current.current;
    executing.current = true;
    stop.current = false;
    setBusy(true); onBusy(true); setProgress(0); setConfirm(false);
    try {
      const outcome = await executeSteps(id, batch, () => stop.current, setProgress);
      if (id === current.current) setResult(outcome);
      await Promise.allSettled([useOperationQueueStore.getState().refreshOperationLogs(),
        ...sources.map(source => source.refreshEnumeration())]);
    } finally {
      executing.current = false;
      if (id === current.current) { setBusy(false); onBusy(false); }
      else void dispose(id);
    }
  }
  if (!scope || !items) return <div className="u3-compare-controls">
    {pending && <span role="status">{zh
      ? `${progressLabels[pending.phase][0]}，两侧已发现 ${pending.observed.toLocaleString()} 项，已核验 ${pending.verified.toLocaleString()} 个文件，共 ${pending.verifiedBytes.toLocaleString()} 字节。尚未生成计划。每次最多读取 4 GiB，限时 30 秒。`
      : `${progressLabels[pending.phase][1]}. Found ${pending.observed.toLocaleString()} entries. Verified ${pending.verified.toLocaleString()} files and ${pending.verifiedBytes.toLocaleString()} bytes across both sides. No plan yet. Each pass allows 4 GiB and 30 seconds.`}</span>}
    {!busy && <button disabled={locked || !ready} onClick={scan}>
      {pending ? (zh ? "继续核验" : "Continue verification") : (zh ? "核验并规划整树同步" : "Verify and plan tree sync")}
    </button>}
    {(busy || pending) && <button onClick={clear}>{zh ? "取消整树核验" : "Cancel tree scan"}</button>}
    {error && <span role="alert">{error.includes("sync_time_limit") || error.includes("sync_read_limit")
      ? (zh ? "核验超出单次读取或时间上限，未生成计划。请选择较小的目录重试。" : "Verification exceeded the read or time limit. No plan was created. Try smaller folders.") :
      error.includes("sync_file_limit") ? (zh ? "存在超过 2 GiB 的文件，未生成计划。" : "A file exceeds 2 GiB. No plan was created.") :
      error.includes("sync_depth") || error.includes("sync_capacity") ? (zh ? "超过 128 层或 20 万项，未生成计划。" : "Depth or entry limit exceeded. No plan was created.") : zh ? "无法完整核验。请检查目录重叠、链接、名称、权限或设备。" : "Verification failed. Check overlap, links, names, access and devices."}</span>}
  </div>;
  const frozen = blocked || !!result || confirm;
  return <section className="sync-plan">
    <strong>{zh ? "整树同步" : "Tree sync"} · {sources[0].browse?.location.displayName} ↔ {sources[1].browse?.location.displayName}</strong>
    <p>{zh ? "可见项目（左 / 右）" : "Visible entries (left / right)"} {scope.visible.join(" / ")} ·
      {zh ? " 跳过隐藏项及其子树（左 / 右）" : " Hidden entries and subtrees skipped (left / right)"} {scope.hidden.join(" / ")} ·
      {zh ? " 差异或待审核" : " Differences or pending review"} {items.length}</p>
    {!scope.mirrorAllowed && <p role="alert">{zh ? "存在无法与历史核对的项目，镜像移除已阻止。请检查操作历史并重新扫描。" :
      "Some items could not be reconciled with History. Mirror removal is blocked. Review History and rescan."}</p>}
    <p>{zh ? "双向模式仅合并单侧新增和有成功基线的单侧更改。取消目录勾选会排除其子树。关闭时在当前项后停止。" :
      "Two-way mode merges additions and verified one-sided changes. Excluding a folder excludes its subtree. Closing stops after this item."}</p>
    <div className="u3-compare-controls">
      {([0, 1, "both"] as const).map((d, i) => <button key={d} disabled={frozen} aria-pressed={direction === d}
        onClick={() => { setDirection(d); setMirror(false); setOverwrite(false); }}>
        {(zh ? ["左 → 右", "右 → 左", "双向"] : ["Left → Right", "Right → Left", "Two-way"])[i]}</button>)}
      {!mirror && <label><input type="checkbox" disabled={frozen} checked={overwrite} onChange={e => setOverwrite(e.target.checked)}/>
        {zh ? "允许覆盖差异文件" : "Allow replacements"}</label>}
      {direction !== "both" && <label><input type="checkbox" disabled={frozen || !scope.mirrorAllowed} checked={mirror} onChange={e => setMirror(e.target.checked)}/>
        {zh ? "单独预览镜像移除" : "Review mirror removals separately"}</label>}
    </div>
    {mirror && <p role="alert">{zh ? "仅将有成功同步记录、源已删除且目标未变的文件移入安全回收站。可从历史恢复。" :
      "Only unchanged targets deleted at source since successful sync go to Safe Trash. Restore from History."}</p>}
    <div className="sync-items" key={page}>
      {items.slice(page * PAGE, (page + 1) * PAGE).map((item, offset) => {
        const index = page * PAGE + offset;
        const step = steps.get(index);
        return <label key={item.path}>
          <input type="checkbox" disabled={frozen || (!step && !excluded.has(item.path))} checked={!!step}
            onChange={() => { const next = new Set(excluded); if (!next.delete(item.path)) next.add(item.path); setExcluded(next); }}/>
          <bdi>{item.path}</bdi>
          <span>{labels[item.state][zh ? 0 : 1]} · {step ? (step.source ? "← " : "→ ") + labels[step.action][zh ? 0 : 1] : (zh ? "跳过" : "Skip")}
            {result?.failed.has(index) && (zh ? " · 执行失败或结果待核实" : " · Failed or unverified")}</span>
        </label>;
      })}
    </div>
    <div className="u3-compare-controls">
      <button disabled={!page} onClick={() => setPage(page-1)}>{zh ? "上一页" : "Previous"}</button>
      {page + 1} / {Math.max(1, Math.ceil(items.length / PAGE))}
      <button disabled={(page+1)*PAGE >= items.length} onClick={() => setPage(page+1)}>{zh ? "下一页" : "Next"}</button>
      {busy ? <button onClick={() => { stop.current = true; }}>{zh ? "当前项后停止" : "Stop after item"}</button> : <>
        <button onClick={clear}>{zh ? "关闭计划" : "Dismiss plan"}</button>
        {confirm && <button onClick={() => setConfirm(false)}>{zh ? "返回审核" : "Back to review"}</button>}
        <button disabled={locked || !selected.length} onClick={() => confirm ? void submit(selected) : setConfirm(true)}>
          {confirm ? (mirror ? (zh ? "确认移入安全回收站" : "Confirm Safe Trash") : (zh ? "确认同步" : "Confirm sync")) :
            result ? (zh ? "复核失败与未执行项" : "Review failed and pending") : (zh ? "审核所选" : "Review selected")} · {selected.length}
        </button>
      </>}
    </div>
    {confirm && <p role="alert">{zh ? "确认执行所有页的所选项，覆盖文件数" : "Confirm selected items across all pages. Files to replace"} · {selected.filter(s => s.action === "copy_replace").length}</p>}
    <div role="status">{busy ? progress + " / " + selected.length : result &&
      (zh ? "本次成功 / 待核实 / 未执行" : "This attempt succeeded / unverified / pending") + " · " +
      [result.completed - result.failed.size, result.failed.size, result.remaining.length].join(" / ")}</div>
  </section>;
}
