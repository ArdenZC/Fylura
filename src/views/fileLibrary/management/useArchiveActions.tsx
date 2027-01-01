import { isTauri } from "@tauri-apps/api/core";
import { useState, type FormEvent } from "react";
import { openFolderDialog } from "../../../utils/openFolderDialog";
import { fileManagementApi as api } from "../../../api/fileManagementApi";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { buttonGhost, buttonPrimary, buttonSecondary } from "../../../utils/tw";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { useFileManagementStore } from "./fileManagementStore";
import { type ManagementPane } from "./useManagementPane";

type ZipExtractTarget = "here" | "same_name_folder" | "chosen_directory";

export function useArchiveActions(ctx: ManagementPane) {
  const {
    t, pane, currentSurface, setNotice, currentPath, panelTriggerRef,
    selectedBrowseEntries, describeError, run, capturedSelection,
    releaseUnused,
  } = ctx;
  const [zipCreateOpen, setZipCreateOpen] = useState(false);
  const [zipOutputDirectory, setZipOutputDirectory] = useState("");
  const [zipOutputName, setZipOutputName] = useState("Archive.zip");
  const [zipOutputError, setZipOutputError] = useState("");
  const [zipExtractOpen, setZipExtractOpen] = useState(false);
  const [zipExtractTarget, setZipExtractTarget] = useState<ZipExtractTarget>("here");
  const [zipConflictPolicy, setZipConflictPolicy] = useState<"skip" | "keep_both">("skip");
  function showZipCreateDialog() {
    const first = selectedBrowseEntries.length === 1 ? selectedBrowseEntries[0] : null;
    const firstName = first?.displayName ?? "Archive";
    const base = first?.entryKind === "directory" ? firstName : firstName.replace(/\.[^.]+$/, "");
    setZipOutputDirectory(currentSurface()?.routingHint ?? currentPath);
    setZipOutputName(`${base || "Archive"}.zip`);
    setZipOutputError("");
    setZipCreateOpen(true);
  }
  async function chooseZipOutputDirectory() {
    try {
      const selected = await openFolderDialog({ directory: true, multiple: false, title: t("fmChooseZipOutputFolder") });
      if (typeof selected === "string") setZipOutputDirectory(selected);
      setZipOutputError("");
    } catch (value) {
      setZipOutputError(describeError(value));
    }
  }
  async function submitZipCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const directory = zipOutputDirectory.trim();
    const name = zipOutputName.trim();
    if (!directory || !name || /[\\/<>:\"|?*]/.test(name) || name === "." || name === "..") {
      setZipOutputError(t("fmZipOutputInvalid"));
      return;
    }
    setZipOutputError("");
    const filename = /\.zip$/i.test(name) ? name : `${name}.zip`;
    const separator = directory.includes("\\") && !directory.includes("/") ? "\\" : "/";
    const outputPath = `${directory.replace(/[\\/]+$/, "")}${separator}${filename}`;
    setZipCreateOpen(false);
    void run(async () => {
      if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
      const tickets = await capturedSelection();
      if (!tickets.length) return;
      const owner = Symbol("archive");
      try {
        if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
        useOperationQueueStore.setState({ operationOwner: owner, activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
        const result = await api.createZip({ ticketIds: tickets.map((ticket) => ticket.id), outputPath, compressionLevel: 6 });
        useFileManagementStore.setState({ results: result.logs });
        await useOperationQueueStore.getState().refreshOperationLogs();
        setNotice(t("fmZipCreated"));
      } finally {
        if (useOperationQueueStore.getState().operationOwner === owner) {
          useOperationQueueStore.setState({ operationOwner: null, activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
        }
        await releaseUnused(tickets.map((ticket) => ticket.id));
      }
    });
  }
  function showZipExtractDialog() {
    setZipExtractTarget("here");
    setZipConflictPolicy("skip");
    setZipExtractOpen(true);
  }
  function zipExtractSelection(target: ZipExtractTarget, conflictPolicy: "skip" | "keep_both", destinationDirectory?: string) {
    void run(async () => {
      if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
      const tickets = await capturedSelection();
      if (tickets.length !== 1 || tickets[0].isDirectory || !/\.zip$/i.test(tickets[0].name)) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("zip_archive_required");
      }
      const owner = Symbol("archive");
      try {
        if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
        useOperationQueueStore.setState({ operationOwner: owner, activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
        const result = await api.extractZip({ ticketId: tickets[0].id, target, destinationDirectory, conflictPolicy });
        useFileManagementStore.setState({ results: result.logs });
        await useOperationQueueStore.getState().refreshOperationLogs();
        setNotice(t("fmZipExtracted"));
      } finally {
        if (useOperationQueueStore.getState().operationOwner === owner) {
          useOperationQueueStore.setState({ operationOwner: null, activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
        }
        await releaseUnused(tickets.map((ticket) => ticket.id));
      }
    });
  }
  async function submitZipExtract(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    let destination: string | undefined;
    if (zipExtractTarget === "chosen_directory") {
      const selectedPath = isTauri()
        ? await openFolderDialog({ directory: true, multiple: false, title: t("fmChooseExtractDestination") })
        : currentSurface()?.routingHint ?? currentPath;
      if (typeof selectedPath !== "string") return;
      destination = selectedPath;
    }
    setZipExtractOpen(false);
    zipExtractSelection(zipExtractTarget, zipConflictPolicy, destination);
  }
  const dialogs = <>
    {zipCreateOpen && <ModalPortal restoreFocus={() => panelTriggerRef.current} onEscape={() => setZipCreateOpen(false)}><div data-confirm-backdrop="true" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-zip-create-title-${pane.id}` : "fm-zip-create-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-zip-create-title-${pane.id}` : "fm-zip-create-title"}>{t("fmChooseZipOutput")}</h2></header>
      <form className="grid gap-3" onSubmit={(event) => void submitZipCreate(event)}>
        <label className="grid gap-1 text-sm">{t("fmZipOutputFolder")}<span className="fm-path" title={displayPathWithoutNamespace(zipOutputDirectory)}>{displayPathWithoutNamespace(zipOutputDirectory) || t("fmChooseZipOutputFolder")}</span><button type="button" className={buttonSecondary} onClick={() => void chooseZipOutputDirectory()}>{t("fmChooseZipOutputFolder")}</button></label>
        <label className="grid gap-1 text-sm">{t("fmZipFilename")}<input value={zipOutputName} onChange={(event) => { setZipOutputName(event.target.value); setZipOutputError(""); }} /></label>
        {zipOutputError && <p role="alert" className="fm-item-error">{zipOutputError}</p>}
        <div className="fm-dialog-actions"><button type="button" className={buttonGhost} onClick={() => setZipCreateOpen(false)}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary} disabled={!zipOutputDirectory.trim() || !zipOutputName.trim()}>{t("fmCreateZip")}</button></div>
      </form>
    </section></div></ModalPortal>}
    {zipExtractOpen && <ModalPortal restoreFocus={() => panelTriggerRef.current} onEscape={() => setZipExtractOpen(false)}><div data-confirm-backdrop="true" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-zip-extract-title-${pane.id}` : "fm-zip-extract-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-zip-extract-title-${pane.id}` : "fm-zip-extract-title"}>{t("fmExtractZip")}</h2></header>
      <form className="grid gap-3" onSubmit={(event) => void submitZipExtract(event)}>
        <label className="grid gap-1 text-sm">{t("fmExtractDestination")}<select value={zipExtractTarget} onChange={(event) => setZipExtractTarget(event.target.value as ZipExtractTarget)}><option value="here">{t("fmExtractHere")}</option><option value="same_name_folder">{t("fmExtractSameNameFolder")}</option><option value="chosen_directory">{t("fmExtractChooseFolder")}</option></select></label>
        <label className="grid gap-1 text-sm">{t("fmZipConflicts")}<select value={zipConflictPolicy} onChange={(event) => setZipConflictPolicy(event.target.value as "skip" | "keep_both")}><option value="skip">{t("fmZipSkipConflicts")}</option><option value="keep_both">{t("fmZipKeepBoth")}</option></select></label>
        <div className="fm-dialog-actions"><button type="button" className={buttonGhost} onClick={() => setZipExtractOpen(false)}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary}>{t("fmExtractZip")}</button></div>
      </form>
    </section></div></ModalPortal>}
  </>;
  return {
    showZipCreateDialog, showZipExtractDialog, dialogs,
  };
}
