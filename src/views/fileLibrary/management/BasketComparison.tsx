import { useEffect, useRef, useState } from "react";
import type { PersistentBasketEntry } from "../../../api/fileManagementApi";
import { fileWorkspaceApi } from "../../../api/fileWorkspaceApi";
import type { Translator } from "../../../types/ui";
import { formatBytes } from "../../../utils/format";
import { buttonSecondary } from "../../../utils/tw";

export function BasketMetadata({ entry }: { entry: PersistentBasketEntry }) {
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
