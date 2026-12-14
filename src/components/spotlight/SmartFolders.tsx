import { useEffect, useRef, useState } from "react";
import { FolderSearch, Pencil, Pin, PinOff, RefreshCw, Trash2 } from "lucide-react";
import { libraryApi } from "../../api/libraryApi";
import type { GlobalSavedQuery, SmartFolder } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { cn, focusVisibleState, inputSurface } from "../../utils/tw";
import { readableError } from "../../utils/viewHelpers";
import { Button, IconButton } from "../ui/Button";

type Action = "rename" | "delete" | "replace";
type Definition = GlobalSavedQuery["globalSearch"];

function definitionForSave(current: Definition | null, days: Definition["modifiedWithinDays"]) {
  if (!days) return current;
  const filters = { ...current?.filters };
  delete filters.modifiedFrom;
  delete filters.modifiedTo;
  return { text: current?.text ?? "", filters, modifiedWithinDays: days };
}

export default function SmartFolders({ t, current, open, expanded, disabled }: {
  t: Translator;
  current: Definition | null;
  open: (definition: Definition) => void;
  expanded: boolean;
  disabled: boolean;
}) {
  const [folders, setFolders] = useState<SmartFolder[]>([]);
  const [loading, setLoading] = useState(true);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [days, setDays] = useState<Definition["modifiedWithinDays"]>();
  const definition = definitionForSave(current, days);
  const [name, setName] = useState("");
  const [editing, setEditing] = useState<{ folder: SmartFolder; action: Action } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const actionButton = useRef<HTMLButtonElement | null>(null);
  const confirmation = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let active = true;
    libraryApi.listSmartFolders().then(list => {
      if (active) setFolders(list);
    }).catch(() => {
      if (active) setError(t("smartFailed"));
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [t]);

  useEffect(() => {
    if (editing?.action === "rename") input.current?.select();
    else if (editing) confirmation.current?.focus();
    else if (actionButton.current?.isConnected) actionButton.current.focus();
  }, [editing]);

  function edit(folder: SmartFolder, action: Action, button: HTMLButtonElement) {
    actionButton.current = button;
    setEditing({ folder, action });
    setName(action === "rename" ? folder.displayName : "");
    setError("");
    setStatus("");
  }

  function reset() {
    setDays(undefined);
    setName("");
    setEditing(null);
    setError("");
  }

  useEffect(() => {
    if (!expanded) reset();
  }, [expanded]);

  async function save(pin?: SmartFolder) {
    if (pending || disabled) return;
    const folder = pin ?? editing?.folder;
    const action = pin ? "pin" : editing?.action;
    setPending(true);
    setError("");
    setStatus("");
    try {
      if (folder && action === "delete") {
        await libraryApi.deleteLibrarySavedView({ id: folder.id, expectedRevision: folder.revision });
        setFolders(previous => previous.filter(item => item.id !== folder.id));
        input.current?.focus();
      } else {
        const query = folder && action !== "replace" ? folder.query : definition && { globalSearch: definition };
        if (!query) return;
        const saved = folder
          ? await libraryApi.updateSmartFolder({
            id: folder.id, expectedRevision: folder.revision, query,
            displayName: action === "rename" ? name.trim() : folder.displayName,
            position: pin ? Number(pin.position === 0) : folder.position
          })
          : await libraryApi.createSmartFolder({ displayName: name.trim(), position: 1, query });
        setFolders(previous => [saved, ...previous.filter(item => item.id !== saved.id)]);
      }
      if (!pin) reset();
      setStatus(t("smartSaved"));
    } catch (reason) {
      const message = readableError(reason);
      setError(message.includes("library_saved_view_conflict") ? t("smartConflict")
        : message.includes("global_search_filter_invalid") ? t("globalSearchFilterSyntax") : t("smartFailed"));
    } finally {
      setPending(false);
    }
  }

  function reopen(folder: SmartFolder) {
    const { text, filters, modifiedWithinDays } = folder.query.globalSearch;
    // Rust emits nulls for absent optionals. Only populated filters should
    // count as active, and a missing source must never become "all sources".
    const active = Object.fromEntries(Object.entries(filters).filter(([, value]) => value != null));
    if (modifiedWithinDays) {
      const now = Math.floor(Date.now() / 1000);
      active.modifiedFrom = now - modifiedWithinDays * 86400;
      active.modifiedTo = now;
    }
    open({ text, filters: active });
  }

  const ordered = [...folders].sort((a, b) => a.position - b.position);
  if (!expanded) {
    const pinned = ordered.filter(folder => folder.position === 0);
    return pinned.length ? (
      <div className="flex max-h-24 flex-wrap gap-1 overflow-y-auto border-b border-[var(--zc-divider)] px-3 py-2">
        {pinned.map(folder => <Button data-spotlight-idle-action key={folder.id} disabled={disabled} size="compact"
          variant="subtle" className="max-w-full" onClick={() => reopen(folder)}>
          <Pin size={12} /><span className="truncate">{folder.displayName}</span>
        </Button>)}
      </div>
    ) : null;
  }
  const confirm = editing && editing.action !== "rename";
  return (
    <section id="spotlight-smart" aria-label={t("smartFolders")}
      className="grid gap-2 border-b border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-4 py-3 text-xs">
      <h3 className="font-semibold">{t("smartFolders")}</h3>
      <p className="text-[var(--zc-text-secondary)]">{definition ? t("smartFolderHelp") : t("smartFolderHint")}</p>
      {loading ? <p role="status">{t("loading")}</p> : (
        <fieldset className="grid min-w-0 gap-2" disabled={disabled || pending}>
          {(!editing || editing.action === "replace") && <label className="flex flex-wrap items-center gap-2">
            {t("smartModified")}
            <select className={cn(inputSurface, "min-h-8 px-2 text-xs")} value={days ?? ""}
              onChange={event => setDays(event.target.value === "7" ? 7 : event.target.value === "30" ? 30 : undefined)}>
              <option value="">{t("smartKeepDates")}</option>
              {[7, 30].map(day => <option key={day} value={day}>{t("smartLastDays").replace("{days}", String(day))}</option>)}
            </select>
          </label>}
          <form className="flex min-w-0 flex-wrap items-center gap-2" onSubmit={event => {
            event.preventDefault();
            void save();
          }}>
            {confirm ? <>
              <p className="w-full break-words">{editing.action === "delete"
                ? <>{editing.folder.displayName} · {t("librarySavedViewDeleteDesc")}</>
                : t("smartReplace").replace("{name}", () => editing.folder.displayName)}</p>
              <Button size="compact" type="submit" variant={editing.action === "delete" ? "danger" : "primary"}
                disabled={editing.action === "replace" && !definition}>
                {editing.action === "delete" ? t("librarySavedViewDeleteConfirm") : t("librarySavedViewUpdate")}
              </Button>
            </> : <>
              <input ref={input} className={cn(inputSurface, "min-h-8 min-w-0 flex-1 px-2 text-xs")}
                placeholder={t("smartFolderName")} aria-label={t("smartFolderName")} maxLength={128}
                value={name} onChange={event => setName(event.target.value)} required />
              <Button size="compact" type="submit" variant="primary" disabled={!name.trim() || (!editing && !definition)}>
                {editing ? t("save") : t("librarySavedViewSave")}
              </Button>
            </>}
            {editing && <button type="button" ref={confirmation} className={cn("px-2 py-1", focusVisibleState)}
              onClick={reset}>{t("cancel")}</button>}
          </form>
          {error && <p role="alert" className="text-[var(--zc-danger-text)]">{error}</p>}
          {status && <span role="status" className="text-[var(--zc-primary-text)]">{status}</span>}
          <div className="max-h-48 overflow-y-auto">
            {ordered.map(folder => {
              const pinned = folder.position === 0;
              const label = (text: string) => text + " · " + folder.displayName;
              return <div key={folder.id} className="flex items-center gap-1">
                <button type="button" className={cn("flex min-w-0 flex-1 items-center gap-2 rounded-md px-1 py-2 text-left hover:bg-[var(--zc-surface-hover)]", focusVisibleState)}
                  disabled={!!editing} title={folder.displayName} onClick={() => reopen(folder)}>
                  <FolderSearch size={15} className="shrink-0 text-[var(--zc-primary-text)]" />
                  <span className="truncate">{folder.displayName}</span>
                </button>
                <IconButton disabled={!!editing} aria-label={label(t(pinned ? "smartUnpin" : "smartPin"))}
                  title={t(pinned ? "smartUnpin" : "smartPin")} onClick={() => void save(folder)}>
                  {pinned ? <PinOff size={14}/> : <Pin size={14}/>}
                </IconButton>
                {([
                  ["replace", t("librarySavedViewUpdate"), RefreshCw],
                  ["rename", t("smartRename"), Pencil],
                  ["delete", t("smartDelete"), Trash2]
                ] as const).map(([action, text, Icon]) => (
                  <IconButton key={action} aria-label={label(text)} title={text}
                    disabled={!!editing || (action === "replace" && !definition)}
                    onClick={event => edit(folder, action, event.currentTarget)}>
                    <Icon size={14} />
                  </IconButton>
                ))}
              </div>;
            })}
          </div>
        </fieldset>
      )}
    </section>
  );
}
