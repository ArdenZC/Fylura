import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { useState } from "react";
import type { Translator } from "../../../types/ui";
import { buttonPrimary, buttonSecondary, cn, inputSurface } from "../../../utils/tw";
import { ConfirmDialog, SideSheet } from "../../shared/ui";
import { countBrowseMarksByTag, deleteCustomTag, getAllBrowseTags, resolveBrowseTagLabel, saveCustomTag, useBrowsePersonalMarksSnapshot } from "./browsePersonalMarksStore";
import { ManagedMarks } from "./ManagedMarks";

interface Props {
  initial: string;
  t: Translator;
  onClose: () => void;
  restoreFocus: () => HTMLElement | null;
  openPlace: (path: string, displayName: string) => Promise<boolean>;
}

export function MarkCollection(props: Props) {
  const { t, onClose, restoreFocus } = props;
  const [managed, setManaged] = useState(false);
  return <SideSheet open title={t("inspectorPersonalMarks")} closeLabel={t("fileLibraryContextClose")}
    onClose={onClose} restoreFocus={restoreFocus} modalId="personal-marks">
    <div className="grid min-w-0 grid-cols-1 gap-4 text-sm" data-mark-collection>
      <div className="flex flex-wrap gap-2">
        {[false, true].map(value => <button key={String(value)} className={managed === value ? buttonPrimary : buttonSecondary}
          aria-pressed={managed === value} onClick={() => setManaged(value)}>{t(value ? "markManaged" : "markLocal")}</button>)}
      </div>
      {managed ? <ManagedMarks t={t} /> : <LocalMarks {...props} />}
    </div>
  </SideSheet>;
}

function LocalMarks({ initial, t, openPlace, onClose }: Props) {
  const marks = useBrowsePersonalMarksSnapshot();
  const tags = getAllBrowseTags();
  const counts = countBrowseMarksByTag();
  const [id, setId] = useState(initial);
  const [star, setStar] = useState(false);
  const [notes, setNotes] = useState(false);
  const [limit, setLimit] = useState(40);
  const [name, setName] = useState("");
  const [editing, setEditing] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState(false);
  const [failedFolder, setFailedFolder] = useState("");
  const selected = tags.find(tag => tag.id === id);
  const items = Object.entries(marks).filter(([, mark]) =>
    (id === "*" || (id === "" ? mark.starred || mark.note.trim() : mark.tagIds.includes(id))) &&
    (!star || mark.starred) && (!notes || mark.note.trim())
  ).sort(([, left], [, right]) => right.updatedAt - left.updatedAt);

  function choose(value: string) {
    setId(value); setEditing(false); setError(false); setName(""); setLimit(40);
  }

  return <>
    <p className="text-xs text-[var(--zc-text-secondary)]">{t("markInfo")}</p>
    <select className={cn(inputSurface, "min-w-0")} aria-label={t("inspectorTagsLabel")} value={id} onChange={event => choose(event.target.value)}>
      <option value="*">{t("markAll")}</option>
      <option value="">{t("navSmartStarredNotes")}</option>
      {tags.map(tag => <option key={tag.id} value={tag.id}>{resolveBrowseTagLabel(tag, t)} · {counts[tag.id] ?? 0}</option>)}
    </select>
    <div className="flex flex-wrap gap-4">
      <label><input type="checkbox" checked={star} onChange={() => setStar(!star)} /> {t("inspectorStarred")}</label>
      <label><input type="checkbox" checked={notes} onChange={() => setNotes(!notes)} /> {t("u4WithNotes")}</label>
    </div>
    <form className="grid min-w-0 grid-cols-1 gap-2 border-y border-[var(--zc-divider)] py-3" onSubmit={event => {
      event.preventDefault();
      try {
        const saved = saveCustomTag(name, t, editing ? id : undefined);
        if (saved) choose(saved.id);
        else setError(true);
      } catch { setError(true); }
    }}>
      <input className={cn(inputSurface, "min-w-0")} value={name} maxLength={80} aria-label={t("markName")}
        placeholder={t("markName")} onChange={event => setName(event.target.value)} />
      <div className="flex flex-wrap gap-2">
        <button className={buttonSecondary} disabled={!name.trim()}>{t(editing ? "u4Save" : "libraryTagCreate")}</button>
        {editing ? <button className={buttonSecondary} type="button" onClick={() => choose(id)}>{t("u4Cancel")}</button>
          : selected?.customName && <>
            <button className={buttonSecondary} type="button" onClick={event => {
              setEditing(true); setName(selected.customName ?? ""); event.currentTarget.form?.querySelector("input")?.focus();
            }}>{t("fmRename")}</button>
            <button className={buttonSecondary} type="button" onClick={() => setConfirm(true)}>{t("libraryTagDeleteConfirm")}</button>
          </>}
      </div>
      {error && <p role="alert">{t("markSaveError")}</p>}
    </form>
    <ConfirmDialog open={confirm} tone="danger" title={t("markDelete")} description={selected?.customName}
      confirmLabel={t("libraryTagDeleteConfirm")} cancelLabel={t("u4Cancel")} onCancel={() => setConfirm(false)} onConfirm={() => {
        setConfirm(false);
        try { deleteCustomTag(id); choose("*"); } catch { setError(true); }
      }} />
    <p role="status">{items.length ? t("markLocal") + " · " + items.length : t("u4Empty")}</p>
    <ul className="grid min-w-0 grid-cols-1 gap-4">
      {items.slice(0, limit).map(([key, mark]) => {
        const path = mark.displayPath || key;
        const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
        const folder = path.slice(0, cut + 1);
        return <li key={key} className="grid min-w-0 grid-cols-1 justify-items-start gap-1 break-all border-b border-[var(--zc-divider)] pb-3">
          <strong>{mark.starred ? "★ " : ""}{path.slice(cut + 1)}</strong>
          {mark.alias && <p className="break-words">{t("inspectorAlias")} · <bdi>{mark.alias}</bdi></p>}
          <p className="text-xs text-[var(--zc-text-secondary)]">{!mark.displayPath ? t("markLegacy") : mark.replaced ? t("markReplaced") : t("markPath")} · {displayPathWithoutNamespace(path)}</p>
          <p>{tags.filter(tag => mark.tagIds.includes(tag.id)).map(tag => resolveBrowseTagLabel(tag, t)).join(" · ")}</p>
          {mark.note && <p className="whitespace-pre-wrap">{mark.note}</p>}
          {folder && mark.displayPath && <button className={buttonSecondary} onClick={async () => {
            if (await openPlace(folder, folder).catch(() => false)) onClose();
            else setFailedFolder(folder);
          }}>{t("markFolder")}</button>}
          {folder && failedFolder === folder && <p role="alert">{t("libraryFileNotFound")}</p>}
        </li>;
      })}
    </ul>
    {items.length > limit && <button className={buttonSecondary} onClick={() => setLimit(limit + 40)}>{t("u4More")}</button>}
  </>;
}
