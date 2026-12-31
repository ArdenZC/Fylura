import { useRef, useState } from "react";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { Copy, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonGhost, buttonPrimary, buttonSecondary, cn, inputSurface, raisedSurface } from "../../../utils/tw";
import {
  MAX_WORKSPACES, MAX_WORKSPACE_NAME, readNamedWorkspaces, writeNamedWorkspaces,
  type NamedWorkspace, type PersistedWorkbench,
} from "./workbenchPersistence";

type Edit = { kind: "create" } | {
  kind: "rename" | "duplicate" | "delete" | "update";
  item: NamedWorkspace;
};

export function NamedWorkspaces({ capture, open, close, restoreFocus, locked }: {
  capture: () => PersistedWorkbench | null;
  open: (snapshot: PersistedWorkbench) => void;
  close: () => void;
  restoreFocus: () => HTMLElement | null;
  locked: boolean;
}) {
  const { t } = useI18nContext();
  const [entries, setEntries] = useState(() => readNamedWorkspaces());
  const [edit, setEdit] = useState<Edit | null>(null);
  const [name, setName] = useState("");
  const [failed, setFailed] = useState(false);
  const create = useRef<HTMLButtonElement>(null);
  const labels = {
    create: t("wbSaveWorkspace"), rename: t("fmRename"), duplicate: t("wbWorkspaceDuplicate"),
    delete: t("wbWorkspaceDelete"), update: t("wbWorkspaceUpdate"),
  };
  const full = entries?.length === MAX_WORKSPACES;
  const confirm = edit?.kind === "delete" || edit?.kind === "update";
  const duplicate = !confirm && entries?.some(entry =>
    entry.name.toLowerCase() === name.trim().toLowerCase() &&
    !(edit?.kind === "rename" && edit.item === entry));

  function start(action: Edit | null) {
    setEdit(action);
    setName(action?.kind === "rename" ? action.item.name : "");
    setFailed(false);
    if (!action) requestAnimationFrame(() => create.current?.focus());
  }

  function save() {
    if (!entries || !edit || duplicate || (!confirm && !name.trim())) return;
    let next: NamedWorkspace[];
    if (edit.kind === "delete") {
      next = entries.filter(entry => entry !== edit.item);
    } else {
      const snapshot = edit.kind === "create" || edit.kind === "update" ? capture() : edit.item.snapshot;
      if (!snapshot) return setFailed(true);
      const item = { name: edit.kind === "update" ? edit.item.name : name.trim(), snapshot };
      next = edit.kind === "create" || edit.kind === "duplicate"
        ? [...entries, item]
        : entries.map(entry => entry === edit.item ? item : entry);
    }
    if (!writeNamedWorkspaces(next)) return setFailed(true);
    setEntries(next);
    start(null);
  }

  return <ModalPortal onEscape={() => edit ? start(null) : close()} restoreFocus={restoreFocus}>
    <div className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4">
      <section role="dialog" aria-modal="true" aria-labelledby="workspace-title"
        className={cn(raisedSurface, "grid max-h-[calc(100vh-2rem)] w-full min-w-0 max-w-lg gap-4 overflow-y-auto p-5 text-sm")}>
        <h2 id="workspace-title" className="text-lg font-semibold">{edit ? labels[edit.kind] : t("wbWorkspaces")}</h2>
        {!edit ? <>
          <p className="text-[var(--zc-text-secondary)]">{t("wbWorkspaceIntro")}</p>
          {entries?.map(item => {
            const tab = item.snapshot.tabs[item.snapshot.activeTabIndex];
            const path = displayPathWithoutNamespace(tab.panes[tab.activePaneIndex].path);
            return <div key={item.name} className="flex min-w-0 flex-wrap items-center gap-1 border-t border-[var(--zc-divider)] pt-2">
              <button className="grid min-w-0 flex-[1_1_12rem] gap-1 rounded-lg p-2 text-left hover:bg-[var(--zc-surface-hover)]"
                aria-label={t("wbWorkspaceOpen") + " " + item.name} disabled={locked} onClick={() => open(item.snapshot)}>
                <strong className="break-all">{item.name}</strong>
                <span className="truncate text-xs text-[var(--zc-text-secondary)]" title={path}>
                  {t("wbWorkspaceTabs")} × {item.snapshot.tabs.length} · {t("wbPane")} × {tab.paneCount} {path && "· " + path}
                </span>
              </button>
              <div className="flex">
                {([["rename", Pencil], ["duplicate", Copy], ["update", RefreshCw], ["delete", Trash2]] as const).map(([kind, Icon]) =>
                  <button key={kind} className={cn(buttonGhost, "px-2")} title={labels[kind]}
                    aria-label={labels[kind] + " " + item.name} disabled={kind === "duplicate" && full}
                    onClick={() => start({ kind, item })}><Icon aria-hidden size={16}/></button>)}
              </div>
            </div>;
          })}
          {full && <p>{t("wbWorkspaceLimit")}</p>}
          <div className="flex flex-wrap justify-end gap-2">
            <button className={buttonSecondary} onClick={close}>{t("close")}</button>
            <button ref={create} className={buttonPrimary} disabled={full || !entries} onClick={() => start({ kind: "create" })}>{labels.create}</button>
          </div>
        </> : <form className="grid min-w-0 gap-4" onSubmit={event => { event.preventDefault(); save(); }}>
          {edit.kind !== "create" && <strong className="break-all">{edit.item.name}</strong>}
          {!confirm && <label className="grid min-w-0 gap-2">{t("wbWorkspaceName")}
            <input autoFocus className={inputSurface} maxLength={MAX_WORKSPACE_NAME} value={name}
              onChange={event => setName(event.target.value)}
              onKeyDown={event => { if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} />
          </label>}
          {duplicate && <p role="alert">{t("wbWorkspaceExists")}</p>}
          <div className="flex flex-wrap justify-end gap-2">
            <button autoFocus={confirm} type="button" className={buttonSecondary} onClick={() => start(null)}>{t("cancel")}</button>
            <button type="submit" className={buttonPrimary} disabled={duplicate || (!confirm && !name.trim())}>{confirm ? labels[edit.kind] : t("save")}</button>
          </div>
        </form>}
        {(!entries || failed) && <p role="alert">{t("wbWorkspaceError")}</p>}
      </section>
    </div>
  </ModalPortal>;
}
