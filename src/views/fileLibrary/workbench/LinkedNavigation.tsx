import { Link2, Unlink } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useI18nContext } from "../../../contexts/AppContexts";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { useFileManagementStore } from "../management/fileManagementStore";
import { workbenchTargetKey, type WorkbenchPane } from "./workbenchModel";

type Source = BrowseSourceOwner;

function usable(s: Source | undefined): s is Source {
  return !!s?.sessionId && s.browse?.sessionId === s.sessionId && !!s.currentPathRef?.id
    && !s.admissionError && !s.admissionLoading && !s.showLocationPicker
    && !s.enumerationError && s.enumerationState !== "failed"
    && !s.pendingChange && !s.changeError && s.changeState !== "refreshing" && s.changeState !== "failed";
}

function complete(s: Source) {
  return s.enumerationState === "complete" && !s.hasMore && !s.skippedEntries
    && !s.queryText.trim() && s.queryEntryKind === "all";
}

function child(s: Source, name: string) {
  if (!complete(s)) return;
  const matches = s.entries.filter(entry => entry.displayName === name);
  const entry = matches[0];
  if (matches.length === 1 && entry.entryKind === "directory" && entry.pathRef?.id
    && entry.entryRef.browseSessionId === s.sessionId
    && !s.breadcrumbs.some(c => c.pathRef.id === entry.pathRef?.id)) return entry;
}

// Each level holds the two independently admitted refs. No paths are constructed.
interface Pair {
  previous: Source[];
  levels: string[][];
  following?: number;
}

export function advanceLink(pair: Pair, now: Source[]) {
  const { previous, levels } = pair;
  if (now.length !== 2 || previous.length !== 2 || !levels.length ||
    now.some((s, i) => !usable(s) || s.sessionId !== previous[i].sessionId)) return false;
  // A restored tab, external rename or detached device invalidates the link.
  // A matching leaf ref alone cannot establish a matching parent chain.
  for (const [i, source] of now.entries()) {
    const tail = source.breadcrumbs.at(-1);
    if (!tail || tail.sessionId !== source.sessionId || tail.pathRef.id !== source.currentPathRef?.id) return false;
    const seen = new Set<string>();
    for (const crumb of source.breadcrumbs) {
      if (crumb.sessionId !== source.sessionId || seen.has(crumb.pathRef.id)) return false;
      seen.add(crumb.pathRef.id);
      const old = previous[i].breadcrumbs.find(c => c.pathRef.id === crumb.pathRef.id);
      if (old && old.label !== crumb.label) return false;
    }
  }
  const expected = levels[levels.length - 1];
  const changed = now.map((s, i) => s.currentPathRef?.id !== expected[i]);
  if (!changed.some(Boolean)) {
    pair.previous = now;
    pair.following = undefined;
    return true;
  }
  // A mirrored request can still be rendering its former target. Never echo it.
  if (pair.following !== undefined) {
    const i = pair.following;
    return !changed[1 - i] && now[i].currentPathRef?.id === previous[i].currentPathRef?.id;
  }
  if (changed.every(Boolean)) return false;
  const i = changed[0] ? 0 : 1;
  const j = 1 - i;
  const source = now[i];
  const peer = now[j];
  const id = source.currentPathRef!.id;
  const ancestor = levels.findIndex(level => level[i] === id);
  if (ancestor >= 0) {
    const oldTrail = previous[i].breadcrumbs;
    if (source.breadcrumbs.length >= oldTrail.length ||
      source.breadcrumbs.some((c, k) => c.pathRef.id !== oldTrail[k]?.pathRef.id)) return false;
    const crumb = peer.breadcrumbs.find(c => c.sessionId === peer.sessionId && c.pathRef.id === levels[ancestor][j]);
    if (!crumb || !peer.navigateToBreadcrumb(crumb)) return false;
    levels.splice(ancestor + 1);
  } else {
    if (source.breadcrumbs.length !== previous[i].breadcrumbs.length + 1 ||
      previous[i].breadcrumbs.some((c,k) => source.breadcrumbs[k]?.pathRef.id !== c.pathRef.id)) return false;
    const crumb = source.breadcrumbs.at(-1);
    if (!crumb || crumb.sessionId !== source.sessionId || crumb.pathRef.id !== id
      || source.breadcrumbs.at(-2)?.pathRef.id !== expected[i]
      || child(previous[i], crumb.label)?.pathRef?.id !== id) return false;
    const match = child(peer, crumb.label);
    if (!match?.pathRef || !peer.navigateInto(match)) return false;
    levels.push(i === 0 ? [id, match.pathRef.id] : [match.pathRef.id, id]);
  }
  pair.following = j;
  return true;
}

export function LinkedNavigation({ panes, activeId, destinationId, locked }: {
  panes: WorkbenchPane[]; activeId: string; destinationId: string; locked: boolean;
}) {
  const { language } = useI18nContext();
  const zh = language === "zh";
  const surfaces = useFileManagementStore(s => s.surfaces);
  const [pair, setPair] = useState<string[] | null>(null);
  const link = useRef<Pair | null>(null);
  const [failed, setFailed] = useState(false);
  const ids = pair ?? [activeId, destinationId];
  const names = ids.map(id => "ABCD"[panes.findIndex(p => p.id === id)]).join(" ↔ ");
  const label = (pair ? (zh ? "取消联动" : "Unlink panes") : (zh ? "联动浏览" : "Link panes")) + " " + names;
  function read() {
    return ids.map(id => {
      const s = surfaces[id]?.read().browseSource;
      const target = panes.find(p => p.id === id)?.controller.getState().workspace.session.currentTarget;
      return usable(s) && target && workbenchTargetKey(target) === workbenchTargetKey(s.target) ? s : undefined;
    });
  }
  useEffect(() => {
    if (!pair) return;
    const sources = read();
    if (locked || !sources.every(usable) || !link.current || !advanceLink(link.current, sources)) {
      link.current = null;
      setPair(null);
      setFailed(true);
    }
  }, [pair, surfaces, locked]);
  return <>
    <button className="wb-side-button" type="button" aria-label={label} aria-pressed={!!pair}
      disabled={!pair && locked} title={label + (zh ? " · 同步进入同名子文件夹" : " · Follow same-name subfolders")}
      onClick={() => {
        setFailed(false);
        link.current = null;
        if (pair) return setPair(null);
        const sources = read();
        if (!sources.every(usable) || !sources.every(complete)) return setFailed(true);
        link.current = { previous: sources, levels: [sources.map(s => s.currentPathRef!.id)] };
        setPair(ids);
      }}>
      {pair ? <Unlink size={15} aria-hidden /> : <Link2 size={15} aria-hidden />}
      {pair && names}
    </button>
    {failed && <button type="button" className="wb-link-warning" onClick={() => setFailed(false)}>
      <span role="status">{zh ? "未联动。请打开两个完整列表，确认子文件夹同名且唯一。" : "Panes unlinked. Check both listings are complete and subfolder names match uniquely."}</span> ×
    </button>}
  </>;
}
