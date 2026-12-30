import { displayPathWithoutNamespace } from "../../utils/viewHelpers";
import { useState, lazy, Suspense } from "react";
import { Eye, FolderOpen, LayoutDashboard, MapPin } from "lucide-react";

import type { StorageRankedEntry, StorageUsage } from "../../types/domain";
import { formatBytes } from "../../utils/format";
import { Button, quietText, sectionHeading } from "../shared/ui";
import { storageCopy } from "./storageUsageCopy";
import "./storageUsage.css";

const StoragePreview = lazy(() => import("./StoragePreview"));
const tabs = ["directories", "files", "types"] as const;
type Tab = typeof tabs[number];
type Cell = { label: string; bytes: number; item?: StorageRankedEntry };
type Props = { finishedAt?: number | null; usage: StorageUsage; disabled: boolean; onChoose: (path: string) => void; onReveal?: (path: string) => void };

const PAGE_SIZE = 24;

export function rankPage(usage: StorageUsage, tab: "files" | "directories", offset: number) {
  const ranked = usage[tab].length;
  const measured = tab === "directories" ? usage.directoryCount : usage.fileCount;
  const direct = tab === "directories" ? usage.directBytes : 0;
  const rows = usage[tab].slice(offset, offset + PAGE_SIZE).map(item => ({ label: item.name, bytes: item.bytes, item }));
  return { rows, ranked, measured, direct, remaining: Math.max(0, usage.logicalBytes - direct - rows.reduce((sum, entry) => sum + entry.bytes, 0)) };
}

export function StorageUsageContent({ usage, finishedAt, language, disabled, onChoose, onReveal }: Props & { language: "zh" | "en" }) {
  const t = storageCopy[language];
  const [tab, setTab] = useState<Tab>(usage.directories.length ? "directories" : "files");
  const [offset, setOffset] = useState(0);
  const [selected, setSelected] = useState(0);
  const [preview, setPreview] = useState<{ file: StorageRankedEntry; trigger: HTMLElement } | null>(null);
  const [failed, setFailed] = useState(false);
  const page = tab === "types" ? null : rankPage(usage, tab, offset);
  const rows: Cell[] = !page
    ? Object.entries(usage.types).map(([key, bytes]) => ({ label: t[key as keyof StorageUsage["types"]], bytes })).sort((a, b) => b.bytes - a.bytes)
    : page.rows;
  const row = rows[selected];
  const item = row?.item;
  const total = usage.logicalBytes;
  const unshown = page?.remaining ?? 0;
  const direct = page?.direct ?? 0;
  const tiles = rows.map((entry, index) => ({ ...entry, index })).filter(entry => entry.bytes > 0);
  if (direct > 0) tiles.push({ label: t.direct, bytes: direct, index: -2 });
  if (unshown > 0) tiles.push({ label: t.remaining, bytes: unshown, index: -1 });
  const choose = (index: number) => { setSelected(index); setFailed(false); setPreview(null); };

  const changePage = (start: number) => { setOffset(start); choose(0); };
  const share = (bytes: number) => formatBytes(bytes) + (total ? " · " + (bytes / total * 100).toFixed(1) + "%" : "");

  return <section className="v340-panel grid gap-2.5 p-3" data-storage-usage aria-label={t.title}>
    <header className="flex flex-wrap items-center justify-between gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <LayoutDashboard size={16} aria-hidden="true" />
        <h3 className={sectionHeading}>{t.title}</h3>
        <span className={quietText}>{t.logical} · {formatBytes(total)} · {usage.fileCount.toLocaleString()} {t.count}</span>
      </div>
      <div className="flex flex-wrap gap-1" role="group" aria-label={t.group}>
        {tabs.map(key => <Button key={key} variant={key === tab ? "secondary" : "ghost"} size="compact" aria-pressed={key === tab}
          onClick={() => { setTab(key); changePage(0); }}>{t[key]}</Button>)}
      </div>
    </header>
    <p className={quietText}>{finishedAt ? new Date(finishedAt * 1000).toLocaleString(language) + " · " : ""}{t.snapshot}</p>
    {!!usage.inspectOnly?.length && <details className="min-w-0 text-xs">
      <summary className="cursor-pointer py-1">{t.inspect} · {usage.inspectOnly.length}</summary>
      {usage.inspectOnly.map(entry => <div key={entry.path} className="flex min-w-0 flex-wrap items-center gap-2 py-1">
        <span className="min-w-0 flex-1 basis-40 truncate" title={displayPathWithoutNamespace(entry.path)}>{displayPathWithoutNamespace(entry.path)}</span>
        <span>{t.logical} {formatBytes(entry.bytes)}</span>
        {entry.allocatedBytes != null && <span>{t.allocated} {formatBytes(entry.allocatedBytes)}</span>}
        {onReveal && <Button variant="ghost" size="compact" disabled={disabled} onClick={() => onReveal(entry.path)}>
          <MapPin size={14} aria-hidden="true" />{t.reveal}
        </Button>}
      </div>)}
    </details>}
    {usage.skipped > 0 && <p className="text-xs text-[var(--zc-warning-text)]" role="status">
      {t.partial} {usage.skipped} · {t.denied} {usage.permissionDenied} · {t.unknown}
    </p>}
    {rows.length ? <>
      <div className="storage-usage-body">
        <div className="storage-usage-map" aria-label={t.map} role="group">
          {tiles.length > 0 ? layout(tiles, total).map(({ label, bytes, index, x, y, w, h }) => {
            const style = { left: x + "%", top: y + "%", width: w + "%", height: h + "%" };
            const title = label + " · " + formatBytes(bytes);
            if (index < 0 || w < 8 || h < 14) return <span key={index} className="storage-usage-tile" style={style} title={title} aria-hidden="true">{w >= 22 && h >= 22 ? label : null}</span>;
            return <button key={index} className="storage-usage-tile" type="button" style={style} title={title}
              aria-label={title} aria-pressed={selected === index} onClick={() => choose(index)}>
              <strong>{label}</strong>{h > 24 && <span>{formatBytes(bytes)}</span>}
            </button>;
          }) : <span className={quietText}>{t.empty}</span>}
        </div>
        <div key={tab + offset} className="storage-usage-list" role="group" aria-label={t[tab]}>
          {rows.map(({ label, bytes, item }, index) => <button key={item?.path ?? label} type="button" title={item && displayPathWithoutNamespace(item.path)}
            aria-pressed={selected === index} onClick={() => choose(index)}>
            <span className="truncate">{offset + index + 1}. {label}</span><span>{formatBytes(bytes)}</span>
          </button>)}
        </div>
      </div>
      {page && <div className="flex flex-wrap items-center gap-2 text-xs">
        <span aria-live="polite">{t.ranked} {offset + 1}–{offset + rows.length} / {page.ranked} · {t.measured} {page.measured}</span>
        {page.ranked > PAGE_SIZE && <>
          <Button size="compact" variant="ghost" disabled={!offset} onClick={() => changePage(offset - PAGE_SIZE)}>{t.previous}</Button>
          <Button size="compact" variant="ghost" disabled={offset + PAGE_SIZE >= page.ranked} onClick={() => changePage(offset + PAGE_SIZE)}>{t.next}</Button>
        </>}
        {direct > 0 && <span>{t.direct} · {share(direct)}</span>}
        {unshown > 0 && <span>{t.remaining} · {share(unshown)}</span>}
      </div>}
      {row && <div className="flex min-w-0 flex-wrap items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-xs" title={item && displayPathWithoutNamespace(item.path)} aria-live="polite">{item ? displayPathWithoutNamespace(item.path) : row.label} · {share(row.bytes)}</span>
        {item && tab === "directories" && <Button variant="secondary" size="compact" disabled={disabled} onClick={() => onChoose(item.path)}><FolderOpen size={14} aria-hidden="true" />{t.choose}</Button>}
        {item && tab === "files" && <Button variant="secondary" size="compact" disabled={disabled || !!preview} onClick={e => { setFailed(false); setPreview({ file: item, trigger: e.currentTarget }); }}><Eye size={14} aria-hidden="true" />{t.preview}</Button>}
        {item && onReveal && <Button variant="ghost" size="compact" onClick={() => onReveal(item.path)}><MapPin size={14} aria-hidden="true" />{t.reveal}</Button>}
      </div>}
      {preview && <Suspense fallback={<span role="status">{t.loading}</span>}>
        <StoragePreview {...preview} loading={t.loading} cancel={t.cancel} onEnd={error => { setPreview(null); setFailed(error); }} />
      </Suspense>}
      {failed && <span role="alert" className="text-xs text-[var(--zc-warning-text)]">{t.unavailable}</span>}
    </> : <p className={quietText}>{t.empty}</p>}
    <p className={quietText}>{t.explanation}</p>
  </section>;
}

interface Tile extends Cell { index: number }
interface Placed extends Tile { x: number; y: number; w: number; h: number }

// Divide along the longer axis near the half-weight boundary. The list stays
// keyboard-accessible even when an entry is too small for a tile label.
export function layout(rows: Tile[], sum: number, x = 0, y = 0, w = 100, h = 100): Placed[] {
  if (!rows.length || sum <= 0) return [];
  if (rows.length === 1) return [{ ...rows[0], x, y, w, h }];
  let split = 1, weight = rows[0].bytes;
  while (split < rows.length - 1 && weight + rows[split].bytes / 2 < sum / 2) weight += rows[split++].bytes;
  const vertical = w * 2 >= h;
  const cut = (vertical ? w : h) * weight / sum;
  return [
    ...layout(rows.slice(0, split), weight, x, y, vertical ? cut : w, vertical ? h : cut),
    ...layout(rows.slice(split), sum - weight, vertical ? x + cut : x, vertical ? y : y + cut, vertical ? w - cut : w, vertical ? h : h - cut)
  ];
}
