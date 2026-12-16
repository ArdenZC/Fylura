import { useEffect, useId, useRef, useState } from "react";
import { tauriApi } from "../../../api/tauriApi";
import type { ContentArtifact, FileLibraryDetail, FileLibraryScopeV2 } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, cn, inputSurface } from "../../../utils/tw";
import { readableError } from "../../../utils/viewHelpers";
import { mutedText } from "../../shared/ui";

type ContentHit = ContentArtifact & { fileName?: string; matchExcerpt?: string };

// SQLite supplies private-use delimiters. Render all document data as plain text.
function excerpt(value: string) {
  return value.split(/(\uE000[^\uE001]*\uE001)/u).map((part, index) =>
    index % 2 ? <mark key={index}>{part.slice(1, -1)}</mark> : part);
}

export function ContentSearchPanel({ scope, expectedLibraryRevision, t, onPreview }: {
  scope: FileLibraryScopeV2 | null;
  expectedLibraryRevision: number;
  t: Translator;
  onPreview?: (file: FileLibraryDetail) => void;
}) {
  const [query, setQuery] = useState("");
  const [contentRevision, setContentRevision] = useState<number | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [results, setResults] = useState<ContentHit[]>([]);
  const [message, setMessage] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [busy, setBusy] = useState(false);
  const requestEpoch = useRef(0);
  const active = useRef<string | null>(null);
  function cancelSearch() {
    const id = active.current;
    active.current = null;
    if (id) void tauriApi.cancelContentQuery(id).catch(() => undefined);
  }
  const search = async (reset: boolean) => {
    if (!scope || busy || !query.trim()) return;
    const epoch = ++requestEpoch.current;
    const submittedQuery = query;
    setBusy(true);
    if (reset) { setResults([]); setCursor(null); setPending(false); }
    setMessage(null);
    try {
      const revision = reset || contentRevision == null ? await tauriApi.getContentCatalogRevision() : contentRevision;
      if (epoch !== requestEpoch.current) return;
      const queryId = crypto.randomUUID();
      active.current = queryId;
      const page = await tauriApi.queryContentArtifacts({ queryId, query: submittedQuery, scope, expectedLibraryRevision, expectedContentRevision: revision, limit: 10, cursor: reset ? null : cursor });
      if (epoch !== requestEpoch.current) return;
      setContentRevision(page.contentRevision);
      setResults((current) => reset ? page.artifacts : [...current, ...page.artifacts]);
      setCursor(page.nextCursor);
      setPending(Boolean(page.verificationPending));
      setMessage(page.verificationPending ? t("contentSearchPartial") : null);
    } catch (error) {
      if (epoch !== requestEpoch.current) return;
      const messageText = readableError(error);
      if (messageText.includes("content_query_timeout")) setMessage(t("contentSearchTimeout"));
      else if (messageText.includes("content_query_cancelled")) setMessage(t("contentSearchCancelled"));
      else if (messageText.includes("content_scope_unavailable") || messageText.includes("content_access_changed")) setMessage(t("contentSearchAccess"));
      else if (messageText.includes("browser_mock_content_unavailable")) setMessage(t("contentSearchUnavailable"));
      else if (messageText.includes("stale") || messageText.includes("revision")) setMessage(t("contentSearchRemount"));
      else setMessage(t("contentSearchFailed"));
      setCursor(null);
      setResults([]);
      setContentRevision(null);
    } finally {
      if (epoch === requestEpoch.current) { active.current = null; setBusy(false); }
    }
  };
  const title = useId();
  const scopeKey = JSON.stringify(scope);
  useEffect(() => {
    // OS permissions can change without a catalog revision while another
    // window is active. Drop both rendered excerpts and outstanding replies.
    function invalidate() {
      requestEpoch.current += 1; cancelSearch();
      setBusy(false);
      setResults([]);
      setCursor(null);
      setContentRevision(null);
      setMessage(null);
    }
    invalidate();
    window.addEventListener("blur", invalidate);
    return () => {
      requestEpoch.current += 1; cancelSearch();
      window.removeEventListener("blur", invalidate);
    };
  }, [scopeKey, expectedLibraryRevision]);

  async function preview(hit: ContentHit) {
    const epoch = ++requestEpoch.current;
    setBusy(true);
    try {
      const file = await tauriApi.getFileLibraryDetail(hit.fileId);
      if (epoch !== requestEpoch.current) return;
      if (file.id !== hit.fileId || file.isStale || file.revision !== expectedLibraryRevision || file.contentRevision !== hit.revision) {
        setMessage(t("contentSearchRemount"));
        setResults([]);
        setCursor(null);
        return;
      }
      onPreview?.(file);
    } catch {
      if (epoch === requestEpoch.current) {
        setResults([]);
        setCursor(null);
        setContentRevision(null);
        setMessage(t("contentSearchFailed"));
      }
    } finally {
      if (epoch === requestEpoch.current) setBusy(false);
    }
  }

  return <section className="grid min-w-0 gap-3" aria-labelledby={title}>
    <h3 id={title} className="text-sm font-semibold">{t("contentSearchTitle")}</h3>
    <p className={mutedText}>{t("contentSearchHelp")}</p>
    <form role="search" aria-labelledby={title} className="flex min-w-0 gap-2" onSubmit={(event) => {
      event.preventDefault();
      void search(true);
    }}>
      <input type="search" aria-labelledby={title} maxLength={256} className={cn(inputSurface, "min-w-0 flex-1")}
        value={query} placeholder={t("contentSearchPlaceholder")} onChange={(event) => {
          requestEpoch.current += 1; cancelSearch();
          setQuery(event.target.value);
          setCursor(null);
          setContentRevision(null);
          setResults([]);
          setMessage(null);
          setBusy(false);
        }} />
      <button type="submit" className={buttonSecondary} disabled={busy || !scope || !query.trim()}>{t("contentSearchAction")}</button>
      {busy && <button type="button" className={buttonSecondary} onClick={() => {
        requestEpoch.current += 1;
        cancelSearch();
        setMessage(t("contentSearchCancelled"));
        setBusy(false);
        setCursor(null);
        setResults([]);
        setContentRevision(null);
      }}>{t("cancel")}</button>}
    </form>
    <p role="status" className={mutedText}>
      {busy ? t("loading") : message ?? (contentRevision !== null && !results.length ? t("contentSearchEmpty") : null)}
    </p>
    {results.length ? <ul className="grid min-w-0 gap-3">{results.map((hit) =>
      <li key={hit.id} className="grid min-w-0 gap-2 border-t border-[var(--zc-divider)] py-2 text-sm [overflow-wrap:anywhere]">
        <strong>{hit.fileName}</strong>
        <p className="text-[var(--zc-text-secondary)]">{hit.matchExcerpt ? excerpt(hit.matchExcerpt) : hit.summary || t("contentNoArtifact")}</p>
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs">{hit.extractorFamily} · {hit.textRetained ? t("contentRetained") : t("contentSummaryOnly")}</span>
          {onPreview ? <button type="button" disabled={busy} className={buttonSecondary} onClick={() => void preview(hit)}>{t("openPreview")}</button> : null}
          <button type="button" className={buttonSecondary} onClick={() => {
            const epoch = requestEpoch.current;
            void tauriApi.revealFileLibraryEntry(hit.fileId).catch(() => {
              if (epoch === requestEpoch.current) setMessage(t("u4RevealUnavailable"));
            });
          }}>{t("libraryRevealFile")}</button>
        </div>
      </li>)}</ul> : null}
    {cursor ? <button type="button" className={buttonSecondary} disabled={busy} onClick={() => void search(false)}>{pending ? t("contentSearchContinue") : t("contentLoadMore")}</button> : null}
  </section>;
}
