import { useEffect, useMemo, useRef, useState } from "react";
import type { PersistentBasketEntry } from "../../../api/fileManagementApi";
import { fileWorkspaceApi } from "../../../api/fileWorkspaceApi";
import type { Translator } from "../../../types/ui";
import { formatBytes } from "../../../utils/format";
import { File, X } from "lucide-react";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { buttonGhost, buttonSecondary } from "../../../utils/tw";

function BasketMetadata({ entry }: { entry: PersistentBasketEntry }) {
  if (entry.status !== "available" || entry.isDirectory || entry.size == null) return null;
  const parent = entry.path.split(/[\\/]/).filter(Boolean).at(-2);
  return <p className="fm-muted break-words">{parent && <><bdi>{parent}</bdi> · </>}{formatBytes(entry.size)}
    {entry.modifiedMs != null && <> · {new Date(entry.modifiedMs).toLocaleString()}</>}</p>;
}

export function BasketComparison({ entries, disabled, t }: {
  entries: PersistentBasketEntry[]; disabled: boolean; t: Translator;
}) {
  const active = useRef<AbortController | null>(null);
  const [status, setStatus] = useState<"busy" | "same" | "different" | "unknown" | null>(null);
  function cancel() {
    active.current?.abort();
    active.current = null;
  }
  useEffect(() => {
    setStatus(null);
    return cancel;
  }, [entries, disabled]);
  const eligible = entries.length === 2 && entries.every(entry => !entry.isDirectory && entry.status === "available");
  async function compare() {
    if (!eligible || disabled || active.current) return;
    const job = new AbortController();
    active.current = job;
    setStatus("busy");
    const result = await fileWorkspaceApi.compareBasket([entries[0].id, entries[1].id], job.signal).catch(() => "unknown" as const);
    if (active.current !== job) return;
    active.current = null;
    setStatus(result);
  }
  return <div className="fm-toolbar">
    <button type="button" className={buttonSecondary} disabled={!eligible || disabled}
      onClick={() => { if (active.current) { cancel(); setStatus(null); } else void compare(); }}>
      {t(status === "busy" ? "fmCancel" : "fmBasketCompare")}
    </button>
    <span role="status" className="fm-muted">
      {t(!eligible ? "fmBasketNeedsFiles" : status === "same" ? "fmBasketSame" : status === "different" ? "fmBasketDifferent"
        : status === "unknown" ? "fmBasketUnknown" : status === "busy" ? "fmBasketComparing" : "fmBasketCompareHint")}
    </span>
  </div>;
}

// Keep only two explicit persistent IDs across pages. The backend reopens and
// verifies both objects. A refresh of either visible entry invalidates its result.
export function BasketList({ entries, total, disabled, t, remove }: {
  entries: PersistentBasketEntry[];
  total: number;
  disabled: boolean;
  t: Translator;
  remove: (id: string) => void;
}) {
  const [picked, setPicked] = useState<PersistentBasketEntry[]>([]);
  const selected = useMemo(() => {
    if (total === 2) return entries;
    return picked.map(item => entries.find(entry => entry.id === item.id) ?? item);
  }, [entries, picked, total]);
  const toggle = (entry: PersistentBasketEntry) => setPicked(current => {
    if (current.some(item => item.id === entry.id)) return current.filter(item => item.id !== entry.id);
    return current.length < 2 ? [...current, entry] : current;
  });
  return <>
    {total >= 2 && <BasketComparison entries={selected} disabled={disabled} t={t} />}
    {total > 2 && selected.map(item =>
      <button key={item.id} className={buttonGhost} title={displayPathWithoutNamespace(item.path)}
        aria-label={t("fmBasketDeselect") + " " + displayPathWithoutNamespace(item.path)}
        disabled={disabled} onClick={() => toggle(item)}>
        {item.name}<X size={14} />
      </button>)}
    {!total && <p className="fm-empty">{t("fmEmptyBasket")}</p>}
    <ul className="fm-basket">{entries.map(entry => {
      const checked = picked.some(item => item.id === entry.id);
      const path = displayPathWithoutNamespace(entry.path);
      return <li key={entry.id}>
        {total > 2 && <input type="checkbox" checked={checked} aria-label={t("fmBasketCompare") + " " + path}
          disabled={disabled || (!checked && (picked.length === 2 || entry.isDirectory || entry.status !== "available"))}
          onChange={() => toggle(entry)} />}
        <File size={16}/><div className="min-w-0"><strong>{entry.name}</strong>
          <p className="fm-path" title={path}>{path}</p>
          <BasketMetadata entry={entry}/>
          <p className="fm-item-status">{t(entry.status === "available" ? "fmBasketStatusAvailable"
            : entry.status === "changed" ? "fmBasketStatusChanged" : entry.status === "offline"
              ? "fmBasketStatusOffline" : "fmBasketStatusUnavailable")}</p>
        </div>
        <button className={buttonGhost} disabled={disabled} aria-label={t("fmRemove") + " " + entry.name}
          onClick={() => remove(entry.id)}><X size={14}/></button>
      </li>;
    })}</ul>
  </>;
}
