import { useMemo, useState } from "react";
import { useI18nContext } from "../../../contexts/AppContexts";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { transferDestinationContextKey, transferSourceContextKey, useFileManagementStore } from "../management/fileManagementStore";
import type { BrowsePresentationEntry as Entry } from "../presentation/contracts";
import type { ComparisonRow } from "./compareFolders";
import { current } from "./syncPlanModel";

const fold = (name: string) => name.normalize("NFC").toLowerCase();

// Released recursive sessions never supply refs. Reconcile all root observations
// before offering the first step using live, generation-bound pane rows.
export function rootRows(rows: ComparisonRow[], left: readonly Entry[], right: readonly Entry[]) {
  const sides = [left, right].map(entries => new Map(entries.map(entry => [entry.displayName, entry])));
  if (sides[0].size !== left.length || sides[1].size !== right.length) return;
  const result: ComparisonRow[] = [];
  for (const row of rows) {
    if (row.status === "unknown" || row.status === "conflict") return;
    if (!row.rootObservation) continue;
    const pair = sides.map(entries => entries.get(row.name));
    for (const [i, entry] of pair.entries()) {
      const snapshot = row.rootObservation[i];
      if (entry && (entry.isHidden || !snapshot || snapshot.kind !== entry.entryKind ||
        entry.size !== snapshot.size || entry.modifiedAt !== snapshot.modifiedAt ||
        entry.materialization !== snapshot.materialization)) return;
      if (!entry && snapshot) return;
      sides[i].delete(row.name);
    }
    result.push({ ...row, left: pair[0], right: pair[1] });
  }
  if (!sides[0].size && !sides[1].size) return result;
}

export function folderSteps(rows: ComparisonRow[]) {
  const counts = new Map<string, number>();
  for (const row of rows) counts.set(fold(row.name), (counts.get(fold(row.name)) ?? 0) + 1);
  return rows.filter(row => {
    if (counts.get(fold(row.name)) !== 1 || !row.name.trim() || row.name.trim() !== row.name ||
        /[\\/\u0000-\u001f\uFFFD]/.test(row.name) || [".", ".."].includes(row.name)) return false;
    const folder = (entry?: Entry) => entry?.entryKind === "directory" && entry.pathRef &&
      entry.materialization === "local" && !entry.isHidden;
    return row.status === "directory" ? folder(row.left) && folder(row.right)
      : (row.status === "left" || row.status === "right") && folder(row[row.status]) &&
        !row[row.status === "left" ? "right" : "left"];
  });
}

interface Props {
  rows: ComparisonRow[];
  sources: BrowseSourceOwner[];
  paneIds: string[];
  activate: (id: string) => void;
  onClose: () => void;
  onEnter: () => void;
  locked: boolean;
}

export function FolderSteps({ rows, sources, paneIds, activate, locked, onClose, onEnter }: Props) {
  const { language, t } = useI18nContext();
  const zh = language === "zh";
  const folders = useMemo(() => folderSteps(rows), [rows]);
  const [choice, setChoice] = useState<ComparisonRow>();
  const [failed, setFailed] = useState(false);
  const [page, setPage] = useState(0);
  const offset = page * 20 < folders.length ? page * 20 : 0;
  if (!folders.length) return null;
  function start(row: ComparisonRow) {
    const store = useFileManagementStore.getState();
    if (locked || store.transferActive || store.transferOpen || store.pendingTransfer || store.pendingAction ||
        paneIds[0] === paneIds[1] || !folders.includes(row)) return false;
    const panes = sources.map((source, i) => current(paneIds[i], source));
    if (panes.some(pane => !pane?.browse || !pane.routingHint) || panes[0]?.routingHint === panes[1]?.routingHint) return false;
    if (row.left && row.right) {
      onEnter();
      return sources[0].navigateInto(row.left) && sources[1].navigateInto(row.right);
    }
    if (choice !== row) { setChoice(row); return true; }
    const i = row.left ? 0 : 1;
    const source = panes[i]!, target = panes[1-i]!;
    const destinationBrowse = { ...target.browse!, syncSource: { ...source.browse!, folder: (row.left ?? row.right)!.entryRef } };
    const paneId = paneIds[1-i];
    activate(paneId);
    useFileManagementStore.setState({ pendingTransfer: {
      paneId, sourcePaneId: paneIds[i], sourceContextKey: transferSourceContextKey(source)!,
      destinationContextKey: transferDestinationContextKey(target, undefined, destinationBrowse)!,
      tickets: [], action: "create_directory", destination: target.routingHint!, destinationBrowse, newName: row.name
    } });
    onClose();
    return true;
  }
  return <details className="sync-plan">
    <summary>{zh ? "逐层同步目录" : "Sync folders by level"} · {folders.length}</summary>
    <p>{zh ? "仅创建空目录。进入两侧同名目录后，重新比较并审核文件。" :
      "Create empty folders only. Open a pair to compare and review files again."}</p>
    {folders.slice(offset, offset + 20).map(row => <div key={row.key} className="u3-compare-controls">
      <bdi>{row.name}</bdi>
      <button disabled={locked} onClick={() => setFailed(!start(row))}>
        {row.status === "directory" ? (zh ? "进入两侧" : "Open both") :
          (choice === row ? (zh ? "确认创建空目录" : "Confirm empty folder") : (zh ? "创建空目录" : "Create empty folder")) +
          (row.left ? (zh ? " · 左 → 右" : " · Left → Right") : (zh ? " · 右 → 左" : " · Right → Left"))}
      </button>
    </div>)}
    {failed && <p role="alert">{zh ? "请检查两个窗格并重新比较。" : "Check both panes and compare again."}</p>}
    {folders.length > 20 && <div className="u3-compare-controls">
      <button disabled={!offset} onClick={() => setPage(page - 1)}>{t("fileLibraryBack")}</button>
      <button disabled={offset + 20 >= folders.length} onClick={() => setPage(offset / 20 + 1)}>{t("fileLibraryForward")}</button>
    </div>}
  </details>;
}
