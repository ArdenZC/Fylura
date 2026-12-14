import { useEffect, useState } from "react";
import { libraryApi } from "../../../api/libraryApi";
import { defaultFileLibraryQuerySpec } from "../../../store/useFileLibraryV2Store";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, cn, inputSurface } from "../../../utils/tw";
import { LibraryMetadataManagerDialog } from "../../vault/components/LibraryMetadataManagerDialog";
import { usePaneProjection } from "../workbench/PaneContext";
import { FilePersonalMetadataEditor } from "./FilePersonalMetadata";

interface Page {
  items: { fileId: string; name: string; isStale: boolean }[];
  more: boolean;
  next?: string | null;
}

async function readPage(filter: string, tag: string, offset: number, cursor?: string): Promise<Page> {
  if (filter !== "files") {
    const result = await libraryApi.personalMetadata({ kind: "list", favorites: filter === "stars", tagId: tag || undefined, offset });
    return { items: result.items, more: result.hasMore };
  }
  const query = defaultFileLibraryQuerySpec;
  const result = await libraryApi.queryFileLibraryV2({
    version: 2, requestId: crypto.randomUUID(), pageSize: 40, cursor,
    query: { ...query, filters: { ...query.filters, tagsAllOf: tag ? [tag] : [] } }
  });
  if (["failed", "snapshot_expired"].includes(result.resultState)) throw Error(result.resultState);
  return { items: result.files.map(file => ({ fileId: file.id, name: file.name, isStale: file.isStale })), more: !!result.nextCursor, next: result.nextCursor };
}

export function ManagedMarks({ t }: { t: Translator }) {
  const { useFileLibraryTagStore } = usePaneProjection();
  const tags = useFileLibraryTagStore(state => state.tags);
  const load = useFileLibraryTagStore(state => state.load);
  const error = useFileLibraryTagStore(state => state.error);
  const [tag, setTag] = useState("");
  const [filter, setFilter] = useState("stars");
  const [page, setPage] = useState<Page>();
  const [cursors, setCursors] = useState<string[]>([]);
  const [failed, setFailed] = useState(false);
  const [manager, setManager] = useState(false);
  const [ids, setIds] = useState<string[]>([]);
  const [editor, setEditor] = useState("");
  useEffect(() => { void load(); }, [load]);
  useEffect(() => {
    let active = true;
    setPage(undefined); setFailed(false); setIds([]); setEditor("");
    readPage(filter, tag, cursors.length * 40, cursors.at(-1))
      .then(value => { if (active) setPage(value); })
      .catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [filter, tag, cursors]);
  return <>
    <p>{t("u4Owner")}</p>
    <select className={cn(inputSurface, "min-w-0")} aria-label={t("markManaged")} value={filter}
      onChange={event => { setFilter(event.target.value); setCursors([]); }}>
      <option value="stars">{t("u4Favorites")}</option>
      <option value="notes">{t("u4WithNotes")}</option>
      <option value="files">{t("files")}</option>
    </select>
    <select className={cn(inputSurface, "min-w-0")} aria-label={t("inspectorTagsLabel")} value={tag}
      onChange={event => { setTag(event.target.value); setCursors([]); }}>
      <option value="">{t("markAll")}</option>
      {tags.map(item => <option key={item.id} value={item.id}>{item.displayName} · {item.usageCount}</option>)}
    </select>
    <button className={buttonSecondary} data-library-manager="tags" onClick={() => setManager(true)}>
      {t("libraryManageTags")} · {ids.length}
    </button>
    <LibraryMetadataManagerDialog kind={manager ? "tags" : null} query={defaultFileLibraryQuerySpec} activeViewId={null}
      selection={ids.length ? { kind: "explicit", fileIds: ids } : null} selectionCount={ids.length} t={t}
      onApplyView={() => {}} onMutated={() => setCursors([])} onClose={() => {
        setManager(false); setCursors([]);
        if (!tags.some(item => item.id === tag)) setTag("");
      }} />
    {(failed || error) && <p role="alert">{t("u4PersonalError")}</p>}
    {!page && !failed && <p role="status">{t("libraryLoadingResults")}</p>}
    {page && !page.items.length && <p role="status">{t("u4Empty")}</p>}
    {page?.items.map(item => <div key={item.fileId} className="min-w-0">
      <div className="flex items-center gap-2">
        <input type="checkbox" aria-label={item.name} checked={ids.includes(item.fileId)} disabled={item.isStale}
          onChange={event => setIds(event.target.checked ? [...ids, item.fileId] : ids.filter(id => id !== item.fileId))} />
        <button className={cn(buttonSecondary, "min-w-0 whitespace-normal break-all text-left")} aria-expanded={editor === item.fileId}
          onClick={() => setEditor(editor === item.fileId ? "" : item.fileId)}>{item.name}{item.isStale ? " · " + t("libraryFileNotFound") : ""}</button>
      </div>
      {editor === item.fileId && <FilePersonalMetadataEditor key={item.fileId} fileId={item.fileId} t={t} />}
    </div>)}
    <div className="flex flex-wrap gap-2">
      <button className={buttonSecondary} disabled={!cursors.length} onClick={() => setCursors(cursors.slice(0, -1))}>{t("u4Back")}</button>
      <button className={buttonSecondary} onClick={() => { void load(); setCursors([]); }}>{t("u4Reload")}</button>
      <button className={buttonSecondary} disabled={!page?.more} onClick={() => setCursors([...cursors, page?.next ?? ""])}>{t("u4More")}</button>
    </div>
  </>;
}
