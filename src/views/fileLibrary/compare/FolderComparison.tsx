import { Eye, LocateFixed } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useI18nContext } from "../../../contexts/AppContexts";
import { useFileManagementStore } from "../management/fileManagementStore";
import { FolderSteps, rootRows } from "./FolderSteps";
import { TreeSync } from "./TreeSync";
import { SyncPlan } from "./SyncPlan";
import { useComparison } from "./useComparison";
import type { Difference } from "./compareFolders";
import "./folderComparison.css";

const LIMIT = 100_000;
const PAGE = 40;
const statuses: Difference[] = ["left", "right", "different", "same", "directory", "conflict", "unknown"];
export function FolderComparison({ paneIds: available, activate, compact = false }: { paneIds: string[]; activate: (id: string) => void; compact?: boolean }) {
  const { t, language } = useI18nContext();
  const zh = language === "zh";
  const [content, setContent] = useState(false);
  const [recursive, setRecursive] = useState(false);
  function label(status: Difference) {
    if (status === "conflict") return zh ? "名称或类型冲突" : "Name or type conflict";
    if (status === "unknown" && (content || recursive)) return zh ? "未核实" : "Unverified";
    if (status === "directory" && recursive) return zh ? "两侧目录" : "Paired folders";
    if (content && status === "same") return zh ? "哈希相同" : "Hashes match";
    if (content && status === "different") return zh ? "内容不同" : "Content differs";
    return t(`u3Status_${status}`);
  }
  const [pair, setPair] = useState([0, 1]);
  const paneIds = pair.map(i => available[i]);
  const surfaces = useFileManagementStore((s) => s.surfaces);
  const [syncBusy, setSyncBusy] = useState(false);
  const transferring = useFileManagementStore((s) => s.transferOpen || s.transferActive);
  const locked = transferring || syncBusy;
  const sources = paneIds.map((id) => surfaces[id]?.read().browseSource);
  const [open, setOpen] = useState(false);
  const [running, setRunning] = useState(false);
  const [filter, setFilter] = useState<Difference | "all">("all");
  const [modified, setModified] = useState(true);
  const [page, setPage] = useState(0);
  const [batchExpanded, setBatchExpanded] = useState(false);
  useEffect(() => setBatchExpanded(false), [compact]);
  const inFlight = useRef(false);
  const trigger = useRef<HTMLButtonElement | null>(null);
  const root = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (!open || syncBusy) return;
    const dismiss = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Element && !root.current?.contains(target) && !target.closest('[aria-modal="true"]')) setOpen(false);
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [open, syncBusy]);
  const [left, right] = sources;
  const ready = !!left?.browse && !!right?.browse && !left.showLocationPicker && !right.showLocationPicker;
  const filteredSource = sources.some((s) => s?.query.text || s?.query.entryKind !== "all");
  const overflow = sources.some((s) => (s?.entries.length ?? 0) > LIMIT);
  const failed = sources.some((s) => s?.enumerationState === "failed");
  const pending = sources.some((s) => !!s?.pendingChange || s?.changeState === "refreshing");
  const complete = ready && sources.every((s) => s?.enumerationState === "complete");
  const incomplete = sources.some((s) => (s?.skippedEntries ?? 0) > 0);
  // Source owners retain all opaque refs and enforce generation/cursor checks. One bounded page per turn.
  useEffect(() => {
    if (!open || !running || locked || inFlight.current || !ready || filteredSource || overflow || failed || pending || complete) return;
    const next = sources.find((s) => s?.enumerationState === "partial");
    if (!next) return;
    const timer = window.setTimeout(() => {
      inFlight.current = true;
      void next.loadNextPage().finally(() => { inFlight.current = false; });
    }, 0);
    return () => clearTimeout(timer);
  }, [open, running, locked, ready, filteredSource, overflow, failed, pending, complete, surfaces, pair]);
  const admitted = open && running && complete && !filteredSource && !overflow && !failed && !pending;
  const canDescend = sources.every(s => !!s?.currentPathRef && s.currentPathRef.id === s.browse?.rootPathRef?.id);
  useEffect(() => { if (!canDescend && ready) setRecursive(false); }, [canDescend, ready]);
  const comparison = useComparison(left, right, admitted && (!recursive || canDescend), modified, content, recursive, incomplete);
  const { rows } = comparison;
  const usable = admitted && comparison.done;
  const planRows = useMemo(() => {
    if (!usable || incomplete || comparison.partial) return;
    return recursive ? rootRows(rows, left!.entries, right!.entries) : rows;
  }, [usable, incomplete, comparison.partial, recursive, rows, left?.entries, right?.entries]);
  const counts = useMemo(() => {
    const counts = { left: 0, right: 0, different: 0, same: 0, directory: 0, conflict: 0, unknown: 0 };
    rows.forEach((row) => counts[row.status]++); return counts;
  }, [rows]);
  const visible = useMemo(() => !usable || filter === "all" ? rows : rows.filter((r) => r.status === filter), [rows, filter, usable]);
  const maxPage = Math.max(0, Math.ceil(visible.length / PAGE) - 1);
  const currentPage = Math.min(page, maxPage);
  function select(side: number, ids: string[]) {
    activate(paneIds[side]); sources[side]?.selectIds(ids);
  }
  function action(side: number, kind: "basket" | "copy_other" | "move_other") {
    if (kind !== "basket") setOpen(false);
    activate(paneIds[side]); useFileManagementStore.getState().requestAction(kind);
  }
  return <section ref={root} className="u3-comparison" data-open={open} aria-label={t("u3Compare")} onKeyDown={(event) => {
    if (event.key === "Escape" && !event.defaultPrevented && open && !syncBusy) {
      event.preventDefault(); event.stopPropagation(); setOpen(false); trigger.current?.focus();
    }
  }}>
    <div className="u3-compare-trigger">
      <button ref={trigger} className="wb-cross-button" aria-expanded={open} disabled={locked}
        onKeyDown={event => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault();
          event.stopPropagation();
          if (!event.repeat) event.currentTarget.click();
        }}
        onClick={() => { setOpen(!open); if (!open) setRunning(true); }}>{t(open ? "u3CloseCompare" : "u3Compare")}</button>
    </div>
    {open && <div className="u3-comparison-panel">
      <div className="u3-compare-controls">
        {available.length > 2 && pair.map((index, side) => <label key={side}>{t(side ? "wbRightPane" : "wbLeftPane")}
          <select value={index} disabled={locked} onChange={event => {
            const next = [...pair]; next[side] = Number(event.target.value); setPair(next); setPage(0);
          }}>{available.map((id, i) => <option key={id} value={i} disabled={pair[1-side] === i}>{i + 1}</option>)}</select>
        </label>)}
        <button className="wb-cross-button" disabled={locked || !ready} onClick={() => {
          setRunning(true); setPage(0); void Promise.all(sources.map((s) => s?.refreshEnumeration()));
        }}>{t("browseRefresh")}</button>
        <button className="wb-cross-button" disabled={locked} onClick={() => setRunning(!running)}>{t(running ? "u3Pause" : "u3Resume")}</button>
        <button aria-pressed={!content} disabled={locked} onClick={() => { setContent(false); setPage(0); }}>{zh ? "快速比较" : "Quick compare"}</button>
        <button aria-pressed={content} disabled={locked} onClick={() => { setContent(true); setPage(0); }}>{zh ? "内容比较" : "Compare contents"}</button>
        <label><input type="checkbox" checked={recursive} disabled={locked || (!canDescend && !recursive)} onChange={e => { setRecursive(e.target.checked); setPage(0); }}/>{zh ? "递归子目录" : "Include subfolders"}</label>
        <label><input type="checkbox" checked={modified && !content} disabled={locked || content} onChange={(e) => { setModified(e.target.checked); setPage(0); }}/>{t("u3CompareModified")}</label>
      </div>
      <p className="u3-compare-help">{content ? (zh ? "BLAKE3 · 仅核验不超过 2 GiB 的本地文件。未核实项不可作为相同结论。" : "BLAKE3 · Local files up to 2 GiB. Unverified pairs are not matches.") : recursive ? (zh ? "递归元数据比较，不证明内容相同。" : "Recursive metadata comparison does not prove equal content.") : t("u3MetadataOnly")}
        {!canDescend && (zh ? " 请直接打开两个根目录以递归比较。" : " Open both folders as roots to include subfolders.")}</p>
      <details className="u3-compare-help"><summary>{t("u3Conditions")}</summary>{zh ? "精确匹配可见名称，不推断卷的大小写规则。每侧当前层最多 10 万项，递归最多 20 万行、128 层。结果为逐项观察，跳过隐藏项。整树同步在执行前重新核验双方文件。" : "Exact visible names, no assumed volume case rules. Up to 100k entries per side at this level or 200k recursive rows, 128 levels deep. Observations are not atomic. Hidden items are skipped. Tree sync rechecks both sides before execution."}</details>
      <div role="status" aria-live="polite">{!ready ? t("u3NeedFolders") : filteredSource ? t("u3ClearFilters") : overflow ? t("u3CompareLimit") : failed ? t("u3CompareFailed") : pending ? t("u3Changed") : !running ? t("u3Paused") : !complete ? `${t("u3Comparing")} ${sources.map((s) => s?.loadedCount ?? 0).join(" / ")}` : comparison.failed ? t("u3CompareFailed") : !usable ? `${t("u3Comparing")} ${comparison.count}` : `${recursive ? (zh ? "递归结果" : "Recursive results") : t("u3Compared")} ${rows.length}`}</div>
      {(incomplete || comparison.partial) && <p role="alert">{t("u3Incomplete")} {t("u3CompareCoverage")}</p>}
      {admitted && !usable && rows.length > 0 && <div className="u3-compare-help" aria-live="polite">
        {zh ? "扫描中 · 首批只读结果，完成后可筛选" : "Scanning · First results are read-only until completion"}
        <ol className="s06-first">{rows.map(row => <li key={row.key}><bdi>{row.name}</bdi> · {label(row.status)}</li>)}</ol>
      </div>}
      {recursive && canDescend && left?.sessionId && right?.sessionId &&
        <TreeSync key={JSON.stringify(sources.map(s => [s?.sessionId, s?.currentPathRef?.id]))}
          sources={[left, right]} ready={!!planRows} locked={transferring} onBusy={setSyncBusy}/>}
      {usable && <>
        <div className="u3-compare-filters" role="group" aria-label={t("u3Filter")}>
          <button aria-pressed={filter === "all"} onClick={() => { setFilter("all"); setPage(0); }}>{t("u3All")} {rows.length}</button>
          {statuses.map((status) => <button key={status} aria-pressed={filter === status} onClick={() => { setFilter(status); setPage(0); }}>
            {label(status)} {counts[status]}
          </button>)}
        </div>
        {planRows && <FolderSteps rows={planRows} sources={[left!, right!]} paneIds={paneIds} activate={activate}
          locked={locked} onClose={() => setOpen(false)} onEnter={() => { setRecursive(false); setPage(0); setFilter("all"); }}/>}
        {planRows && <SyncPlan rows={planRows} sources={[left!, right!]} paneIds={paneIds} activate={activate} onClose={() => setOpen(false)} locked={locked}/>}
        {!recursive && <details className="u3-batch-details" open={batchExpanded} onToggle={(event) => setBatchExpanded(event.currentTarget.open)}>
        <summary>{t("u3BatchActions")} · {t("wbLeftPane")} {left?.selectedCount ?? 0} / {t("wbRightPane")} {right?.selectedCount ?? 0}</summary>
        <div className="u3-batch-actions">{sources.map((source, side) => <div key={paneIds[side]}>
          <strong>{t(side ? "wbRightPane" : "wbLeftPane")} · {source?.selectedCount ?? 0}</strong>
          <button disabled={locked} onClick={() => select(side, visible.flatMap((r) => {
            const entry = side ? r.right : r.left; return entry ? [entry.entryRef.entryId] : [];
          }))}>{t("u3SelectFiltered")}</button>
          <button disabled={locked} onClick={() => select(side, [])}>{t("libraryClearSelection")}</button>
          <button disabled={locked || !source?.selectedCount || source.selectedCount > 1000} onClick={() => action(side, "basket")}>{t("fmAddBasket")}</button>
          <button disabled={available.length !== 2 || locked || !source?.selectedCount || source.selectedCount > 1000} onClick={() => action(side, "copy_other")}>{t("wbCopyOther")}</button>
          <button disabled={available.length !== 2 || locked || !source?.selectedCount || source.selectedCount > 1000} onClick={() => action(side, "move_other")}>{t("wbMoveOther")}</button>
        </div>)}</div>
        <details className="u3-compare-help"><summary>{t("u3BatchLimits")}</summary>{t("u3BatchHelp")}</details>
        </details>}
        <div className="u3-compare-table" role="table" aria-label={t("u3CompareResults")}>
          <div role="row" className="u3-compare-row">{recursive ? <><span role="columnheader" className="s06-relative">{zh ? "相对路径" : "Relative path"}</span><span role="columnheader">{t("u3Filter")}</span></> : <><span role="columnheader">{t("wbLeftPane")}</span><span role="columnheader">{t("u3Filter")}</span><span role="columnheader">{t("wbRightPane")}</span></>}</div>
          {visible.slice(currentPage * PAGE, (currentPage + 1) * PAGE).map((row) => <div role="row" className="u3-compare-row" key={row.key}>
            {recursive ? <><span role="cell" className="s06-relative">{row.name}</span><span role="cell">{label(row.status)}</span></> : [0, 1, 2].map((cell) => cell === 1 ? <span role="cell" key={cell} className={`u3-status-${row.status}`}>{label(row.status)}</span> : (() => {
              const side = cell === 0 ? 0 : 1; const entry = side ? row.right : row.left;
              return <span role="cell" key={cell}>{entry ? <><label title={`${entry.displayName} · ${entry.size ?? "—"} B · ${entry.modifiedAt === undefined ? "—" : new Date(entry.modifiedAt * 1000).toLocaleString()}`}>
                <input type="checkbox" disabled={locked} aria-label={`${t(side ? "wbRightPane" : "wbLeftPane")}: ${entry.displayName}`} checked={sources[side]!.selectedIds.has(entry.entryRef.entryId)} onChange={(event) => {
                  const ids = new Set(sources[side]!.selectedIds); if (event.target.checked) ids.add(entry.entryRef.entryId); else ids.delete(entry.entryRef.entryId); select(side, [...ids]);
                }}/><span>{entry.entryKind === "directory" ? "▸ " : ""}{entry.displayName}</span>
              </label><button className="u3-locate" disabled={locked} aria-label={`${zh ? "预览" : "Preview"} ${entry.displayName}`} onClick={event => {
                activate(paneIds[side]); surfaces[paneIds[side]]?.read().previewEntry?.(entry, event.currentTarget);
              }}><Eye size={13}/></button>{entry.entryKind === "directory" && <button className="u3-locate" disabled={locked} aria-label={`${zh ? "进入" : "Enter"} ${entry.displayName}`} onClick={() => { activate(paneIds[side]); sources[side]?.navigateInto(entry); }}>↳</button>}<button className="u3-locate" disabled={locked} title={t("u3Locate")} aria-label={`${t("u3Locate")}: ${t(side ? "wbRightPane" : "wbLeftPane")} ${entry.displayName}`}
                onClick={() => {
                  activate(paneIds[side]); sources[side]?.setFocusedId(entry.entryRef.entryId);
                  requestAnimationFrame(() => document.querySelector<HTMLElement>(`[data-pane-id="${paneIds[side]}"] [data-shared-file-list-source], [data-pane-id="${paneIds[side]}"] [data-shared-file-grid-source]`)?.focus({ preventScroll: true }));
                }}><LocateFixed size={13}/></button></> : "—"}</span>;
            })())}
          </div>)}
        </div>
        <div className="u3-compare-controls u3-compare-pagination" role="navigation" aria-label={t("u3CompareResults")}><button disabled={currentPage === 0} onClick={() => setPage(currentPage - 1)}>{t("fileLibraryBack")}</button><span>{currentPage + 1} / {maxPage + 1}</span><button disabled={currentPage >= maxPage} onClick={() => setPage(currentPage + 1)}>{t("fileLibraryForward")}</button></div>
      </>}
    </div>}
  </section>;
}
