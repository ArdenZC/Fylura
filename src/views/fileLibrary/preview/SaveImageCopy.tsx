import { useId, useRef, useState } from "react";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { fileManagementApi, type TransferPreview } from "../../../api/fileManagementApi";
import type { Translator } from "../../../types/ui";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { exportGeometry, exportRasterEdit, type ImageEdit } from "./imageEdits";

export interface OriginalImage {
  previewId: string;
  requestId: string;
  sourceVersion: string;
  assetToken: string;
  size: [number, number];
  name: string;
}

export function SaveImageCopy({
  source,
  image,
  edits,
  t,
  dismiss,
  done,
}: {
  source: OriginalImage;
  image: HTMLImageElement;
  edits: readonly ImageEdit[];
  t: Translator;
  dismiss: () => void;
  done: (name: string) => void;
}) {
  const heading = useId();
  const nameRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(
    () =>
      Array.from(source.name.replace(/\.[^.]+$/, ""))
        .slice(0, 55)
        .join("") +
      t("previewImageSuffix") +
      ".png"
  );
  const [plan, setPlan] = useState<TransferPreview>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const { size, name: originalName, ...identity } = source;
  const {
    crop: [, , width, height],
  } = exportGeometry({ width: image.naturalWidth, height: image.naturalHeight }, size, edits);
  const target = plan?.rows[0]?.preview;
  const goBack = () => {
    if (busy) return;
    if (plan) {
      setPlan(undefined);
      requestAnimationFrame(() => nameRef.current?.focus());
    } else dismiss();
  };
  async function submit() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      if (!plan) {
        const filename = name.trim();
        if (!filename || /[\\/:*?"<>|]/.test(filename) || filename === "." || filename === "..")
          throw Error("image_name_invalid");
        const edit = exportRasterEdit(image, size, edits);
        const preview = await fileManagementApi.previewImageCopy({
          ...identity,
          edit,
          name: /\.png$/i.test(filename) ? filename : filename + ".png",
        });
        const row = preview.rows[0];
        if (
          !preview.id ||
          preview.rows.length !== 1 ||
          row.error ||
          row.skipped ||
          !row.preview?.is_executable ||
          row.preview.operation_type !== "create_file" ||
          !row.preview.requires_confirmation
        )
          throw Error(row.error ?? "image_copy_invalid");
        setPlan(preview);
      } else {
        const result = await fileManagementApi.executeTransfer({ previewId: plan.id, confirmed: true });
        const log = result.logs[0];
        if (result.logs.length !== 1 || log?.status !== "success" || log.operation_type !== "create_file")
          throw Error(log?.error_message ?? "image_copy_failed");
        done(log.new_name);
      }
    } catch (e) {
      const reason = String(e);
      setPlan(undefined);
      setError(
        t(
          reason.includes("transfer_target_exists")
            ? "previewImageConflict"
            : reason.includes("name_invalid")
              ? "previewImageNameError"
              : reason.includes("source_changed") || reason.includes("preview_stale")
                ? "previewImageStale"
                : reason.includes("native_required")
                  ? "previewImageNative"
                  : "previewImageSaveError"
        )
      );
      requestAnimationFrame(() => nameRef.current?.focus());
    } finally {
      setBusy(false);
    }
  }

  return (
    <ModalPortal modalId="save-preview-copy" initialFocusRef={nameRef} onEscape={goBack}>
      <div
        className="zc-image-overlay"
        data-preview-editing="true"
        onKeyDown={(e) => {
          if (e.key !== "Tab" && (e.key !== "Escape" || e.nativeEvent.isComposing)) e.stopPropagation();
        }}
      >
        <section role="dialog" aria-modal="true" aria-labelledby={heading} className="zc-image-save">
          <h3 id={heading}>{t("previewImageSave")}</h3>
          <p>
            {originalName} · {size[0]} × {size[1]}
          </p>
          {target ? (
            <div className="zc-image-target" aria-live="polite">
              <strong>{target.new_name}</strong>
              <span>{displayPathWithoutNamespace(plan!.destinationDirectory)}</span>
            </div>
          ) : (
            <label>
              {t("previewImageName")}
              <input
                ref={nameRef}
                value={name}
                disabled={busy}
                maxLength={128}
                onChange={(e) => {
                  setName(e.target.value);
                  setError("");
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.nativeEvent.isComposing && !e.repeat) {
                    e.preventDefault();
                    void submit();
                  }
                }}
              />
            </label>
          )}
          <strong>
            PNG · {width} × {height}
          </strong>
          <p>{t("previewImageExportNote")}</p>
          {error && <p role="alert">{error}</p>}
          <div className="zc-image-tools">
            <button type="button" disabled={busy} onClick={goBack}>
              {t(target ? "previewImageBack" : "previewImageCancel")}
            </button>
            <button
              type="button"
              disabled={busy || !name.trim()}
              className="zc-image-primary"
              onClick={() => void submit()}
            >
              {t(busy ? "previewImageSaving" : target ? "previewImageConfirmSave" : "previewImageCheck")}
            </button>
          </div>
        </section>
      </div>
    </ModalPortal>
  );
}
