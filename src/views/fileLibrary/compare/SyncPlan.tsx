import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { useI18nContext } from "../../../contexts/AppContexts";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import type { ComparisonRow } from "./compareFolders";
import { prepareSyncCopy, SYNC_LIMIT, syncCandidates, syncSelection, type Side } from "./syncPlanModel";
import "./syncPlan.css";

interface Props {
  rows: readonly ComparisonRow[];
  sources: BrowseSourceOwner[];
  paneIds: string[];
  activate: (id: string) => void;
  onClose: () => void;
  locked: boolean;
}
const PAGE = 30;

export function SyncPlan(props: Props) {
  const { language } = useI18nContext();
  const [side, setSide] = useState<Side>();
  const [snapshot, setSnapshot] = useState(props.rows);
  if (snapshot !== props.rows) {
    setSnapshot(props.rows);
    setSide(undefined);
  }
  return <section className="sync-plan">
    <div className="u3-compare-controls">
      <strong>{language === "zh" ? "单向同步" : "One-way sync"}</strong>
      {(["left", "right"] as const).map((direction, i) =>
        <button key={direction} disabled={props.locked} aria-pressed={side === direction}
          onClick={() => setSide(side === direction ? undefined : direction)}>
          {(language === "zh" ? ["左 → 右", "右 → 左"] : ["Left → Right", "Right → Left"])[i]}
        </button>)}
    </div>
    {side && <Review key={JSON.stringify([side, ...props.paneIds])} {...props} side={side}/>}
  </section>;
}

function Review({ rows, side, sources, paneIds, locked, activate, onClose }: Props & { side: Side }) {
  const { language, t } = useI18nContext();
  const zh = language === "zh";
  const index = side === "left" ? 0 : 1;
  const [changed, setChanged] = useState(false);
  const [excluded, setExcluded] = useState(new Set<string>());
  const [page, setPage] = useState(0);
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const live = useRef(false);
  useLayoutEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const { candidates, blocked } = useMemo(() => syncCandidates(rows, side), [rows, side]);
  const { selected, bytes, conflicts } = useMemo(() => syncSelection(candidates, changed, excluded), [candidates, changed, excluded]);
  const pages = Math.ceil(candidates.length / PAGE);
  const count = selected.length;
  async function submit() {
    setBusy(true);
    setFailed(false);
    try {
      if (await prepareSyncCopy(sources, paneIds, index, selected, () => live.current, activate)) {
        onClose();
        return;
      }
    } catch {
      // Ticket capture failed. No operation has been submitted.
    }
    setFailed(true);
    setBusy(false);
    setConfirm(false);
  }
  return <>
    <p>{zh ? "仅复制当前层级的文件。默认仅复制目标缺少的同名文件。跳过隐藏文件、文件夹、名称不明确或不可用的项目。不会同步删除。" :
      "Current folder only. Copy files missing by exact name by default. Hidden files, folders, ambiguous names and unavailable items are skipped. Deletions never propagate."}</p>
    <label><input type="checkbox" disabled={busy || locked} checked={changed}
      onChange={e => { setChanged(e.target.checked); setConfirm(false); }}/>
      {zh ? "包含不同的同名文件，交由传输处理冲突" : "Include differing files and review name conflicts in Transfer"}
    </label>
    {candidates.length > 0 && <div className="sync-items" key={page}>
      {candidates.slice(page * PAGE, (page + 1) * PAGE).map(({ entry, changed: differs }) => {
        const id = entry.entryRef.entryId;
        return <label key={id}>
          <input type="checkbox" disabled={busy || locked || (differs && !changed)}
            checked={(!differs || changed) && !excluded.has(id)}
            onChange={() => {
              const next = new Set(excluded);
              if (!next.delete(id)) next.add(id);
              setExcluded(next);
              setConfirm(false);
            }}/>
          <bdi>{entry.displayName}</bdi>
          <span>{differs ? (zh ? "不同" : "Different") : (zh ? "缺少" : "Missing")} · {entry.size?.toLocaleString()} B</span>
        </label>;
      })}
    </div>}
    {pages > 1 && <div className="u3-compare-controls">
      <button disabled={!page} onClick={() => setPage(page-1)}>{t("fileLibraryBack")}</button>
      {page + 1} / {pages}
      <button disabled={busy || locked} onClick={() => {
        setExcluded(new Set(candidates.filter((_, i) => Math.floor(i / PAGE) !== page).map(item => item.entry.entryRef.entryId)));
        setConfirm(false);
      }}>{zh ? "仅选择本页" : "Select this page only"}</button>
      <button disabled={page+1 >= pages} onClick={() => setPage(page+1)}>{t("fileLibraryForward")}</button>
    </div>}
    <p role="status">{zh ? "复制" : "Copy"} {count} · {bytes.toLocaleString()} B · {zh ? "预计冲突" : "Expected conflicts"} {conflicts} · {zh ? "已阻止" : "Blocked"} {blocked}</p>
    {count > SYNC_LIMIT && <p role="alert">{zh ? "每次最多复制 1,000 个文件。" : "Select up to 1,000 files per copy."}</p>}
    {failed && <p role="alert">{zh ? "无法准备复制。请检查两个窗格并重新比较。" : "Could not prepare copy. Check both panes and compare again."}</p>}
    {confirm && <p>{zh ? "确认后将检查并复制文件。" : "Transfer will check and copy these files on confirmation."}</p>}
    <div className="u3-compare-controls">
      {confirm && <button disabled={busy} onClick={() => setConfirm(false)}>{zh ? "取消" : "Cancel"}</button>}
      <button disabled={busy || locked || !count || count > SYNC_LIMIT} onClick={() => confirm ? void submit() : setConfirm(true)}>
        {busy ? (zh ? "准备中…" : "Preparing…") : confirm ? (zh ? "确认复制" : "Confirm copy") : (zh ? "核对复制计划" : "Review copy")}
        {" · "}{index === 0 ? (zh ? "左 → 右" : "Left → Right") : (zh ? "右 → 左" : "Right → Left")}
      </button>
    </div>
  </>;
}
