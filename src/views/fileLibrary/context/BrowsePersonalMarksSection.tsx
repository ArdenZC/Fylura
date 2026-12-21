import { useEffect, useState } from "react";
import { Columns2, Plus, Sparkles, Star, X } from "lucide-react";
import { requestSettingsSection } from "../../../components/spotlight/commandRegistry";
import { useNavigationContext } from "../../../contexts/AppContexts";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, cn, focusVisibleState } from "../../../utils/tw";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { usePreviewExperience } from "../preview/PreviewExperienceProvider";
import {
  saveCustomTag,
  getAllBrowseTags,
  type MarkTarget,
  resolveBrowseTagLabel,
  updateBrowseMarks,
  useBrowsePersonalMarksSnapshot
} from "./browsePersonalMarksStore";

import { useMarkTargets } from "./useMarkTargets";

export function BrowsePersonalMarksSection({
  entry,
  t,
  onOpenPreview
}: {
  entry: BrowsePresentationEntry;
  t: Translator;
  onOpenPreview?: (trigger: HTMLButtonElement) => void;
}) {
  const targets = useMarkTargets([entry]);
  const target = targets?.[0];
  if (!target) return <p className="p-3 text-xs" role="status">{t(targets ? "markUnavailable" : "libraryLoadingResults")}</p>;
  return <MarkEditor key={target.key} target={target} t={t} onOpenPreview={onOpenPreview} />;
}

function MarkEditor({ target, t, onOpenPreview }: {
  target: MarkTarget; t: Translator; onOpenPreview?: (trigger: HTMLButtonElement) => void;
}) {
  const mark = useBrowsePersonalMarksSnapshot()[target.key];
  const { setView } = useNavigationContext();
  const { state: previewState, controller: previewController } = usePreviewExperience();
  const [error, setError] = useState(false);
  function update(updater: Parameters<typeof updateBrowseMarks>[1]) {
    try { updateBrowseMarks([target], updater); setError(false); return true; }
    catch { setError(true); return false; }
  }
  const starred = mark?.starred ?? false;
  const tagIds = mark?.tagIds ?? [];
  const [noteDraft, setNoteDraft] = useState(mark?.note ?? "");
  const [alias, setAlias] = useState(mark?.alias ?? "");
  useEffect(() => setAlias(mark?.alias ?? ""), [mark?.alias]);
  const [noteSavedFlash, setNoteSavedFlash] = useState(false);
  const [tagPickerOpen, setTagPickerOpen] = useState(false);
  const [customTagInput, setCustomTagInput] = useState("");

  useEffect(() => {
    setNoteDraft(mark?.note ?? "");
  }, [mark?.note]);

  const allTags = getAllBrowseTags();
  const attachedTags = allTags.filter((tag) => tagIds.includes(tag.id));
  const availableTags = allTags.filter((tag) => !tagIds.includes(tag.id));

  function toggleStar() {
    update((prev) => ({ starred: !prev.starred }));
  }

  function addTag(tagId: string) {
    update(
      (prev) => ({ tagIds: prev.tagIds.includes(tagId) ? prev.tagIds : [...prev.tagIds, tagId] })
    );
    setTagPickerOpen(false);
  }

  function removeTag(tagId: string) {
    update(
      (prev) => ({ tagIds: prev.tagIds.filter((id) => id !== tagId) })
    );
  }

  function saveNote() {
    if (!update(() => ({ note: noteDraft }))) return;
    setNoteSavedFlash(true);
    window.setTimeout(() => setNoteSavedFlash(false), 1600);
  }

  function saveAlias() {
    if (update(() => ({ alias }))) setAlias(alias.trim());
  }

  return (
    <div className="zc-browse-personal-marks" data-browse-personal-marks="true">
      {error && <p role="alert">{t("markSaveError")}</p>}
      <div className="zc-personal-row">
        <span className="zc-personal-label">{t("inspectorPersonalMarks")}</span>
        <button
          type="button"
          aria-pressed={starred}
          onClick={toggleStar}
          className={cn("zc-personal-star-btn", starred && "is-starred", focusVisibleState)}
        >
          <Star size={12.5} fill={starred ? "currentColor" : "none"} aria-hidden="true" />
          <span>{t(starred ? "inspectorStarred" : "inspectorStarAction")}</span>
        </button>
      </div>

      <div className="grid min-w-0 gap-1 text-xs">
        <label className="grid min-w-0 gap-1">
          <span className="zc-personal-label">{t("inspectorAlias")}</span>
          <input className={cn("min-w-0 rounded-md bg-[var(--zc-surface)] p-2", focusVisibleState)}
            maxLength={80} value={alias} onChange={event => setAlias(event.target.value)}
            onKeyDown={event => {
              if (event.key === "Enter" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
                event.preventDefault();
                event.stopPropagation();
                saveAlias();
              }
            }} />
        </label>
        <span className="text-[var(--zc-text-secondary)]">{t("inspectorAliasHint")}</span>
        <button className={cn("zc-personal-link-btn justify-self-start", focusVisibleState)} type="button"
          disabled={alias === (mark?.alias ?? "")} onClick={saveAlias}>
          {t("inspectorSaveAlias")}
        </button>
      </div>
      <div className="zc-personal-tags-block">
        <div className="zc-personal-row">
          <span className="zc-personal-label">{t("inspectorTagsLabel")}</span>
          <div className="relative">
            <button
              type="button"
              className={cn("zc-personal-link-btn", focusVisibleState)}
              aria-expanded={tagPickerOpen}
              onClick={() => setTagPickerOpen((open) => !open)}
            >
              {t("inspectorAddTag")}
            </button>
            {tagPickerOpen ? (
              <div className="zc-tag-picker-popover" role="menu">
                {availableTags.map((tag) => (
                  <button
                    key={tag.id}
                    type="button"
                    role="menuitem"
                    className="zc-tag-picker-item"
                    onClick={() => addTag(tag.id)}
                  >
                    <i className="zc-tag-dot" style={{ backgroundColor: tag.color }} aria-hidden="true" />
                    <span>{resolveBrowseTagLabel(tag, t)}</span>
                  </button>
                ))}
                <form
                  className="zc-tag-picker-create"
                  onSubmit={(event) => {
                    event.preventDefault();
                    let created;
                    try { created = saveCustomTag(customTagInput, t); } catch { setError(true); return; }
                    setError(!created);
                    if (created) {
                      setCustomTagInput("");
                      addTag(created.id);
                    }
                  }}
                >
                  <input
                    maxLength={80} aria-label={t("markName")}
                    value={customTagInput}
                    onChange={(event) => setCustomTagInput(event.target.value)}
                    placeholder={t("inspectorTagsLabel")}
                  />
                  <button type="submit" disabled={!customTagInput.trim()} aria-label={t("inspectorAddTag")}>
                    <Plus size={12} aria-hidden="true" />
                  </button>
                </form>
              </div>
            ) : null}
          </div>
        </div>
        {attachedTags.length > 0 ? (
          <div className="zc-personal-tags-wrap">
            {attachedTags.map((tag) => (
              <span key={tag.id} className="zc-personal-tag-chip">
                <i className="zc-tag-dot" style={{ backgroundColor: tag.color }} aria-hidden="true" />
                <span>{resolveBrowseTagLabel(tag, t)}</span>
                <button
                  type="button"
                  aria-label={`${t("fmRemove")}: ${resolveBrowseTagLabel(tag, t)}`}
                  onClick={() => removeTag(tag.id)}
                >
                  <X size={10} aria-hidden="true" />
                </button>
              </span>
            ))}
          </div>
        ) : null}
      </div>

      <div className="zc-personal-note-block">
        <div className="zc-personal-row">
          <label className="zc-personal-label" htmlFor="browse-inspector-personal-note">
            {t("inspectorPersonalNoteLabel")}
          </label>
        </div>
        <textarea
          id="browse-inspector-personal-note"
          maxLength={16000}
          rows={2}
          value={noteDraft}
          onChange={(event) => setNoteDraft(event.target.value)}
          placeholder={t("inspectorPersonalNotePlaceholder")}
          className="zc-personal-note-textarea"
        />
        <div className="zc-personal-note-foot">
          <span className="zc-personal-note-hint">{noteSavedFlash ? t("inspectorNoteSaved") : t("inspectorPersonalNoteLocalHint")}</span>
          <button
            type="button"
            className={cn("zc-personal-link-btn", focusVisibleState)}
            onClick={saveNote}
          >
            {t("inspectorSaveNote")}
          </button>
        </div>
      </div>

      <div className="zc-inspector-bottom-actions">
        <button
          type="button"
          className={cn(buttonSecondary, "zc-inspector-foot-btn")}
          onClick={() => {
            setView("settings");
            requestSettingsSection("settings-privacy");
          }}
        >
          <Sparkles size={13} aria-hidden="true" />
          <span>{t("inspectorContentUnderstand")}</span>
        </button>
        <button
          type="button"
          className={cn(buttonSecondary, "zc-inspector-foot-btn")}
          onClick={(event) => {
            if (previewState.host === "floating") {
              void previewController.pin();
            } else {
              onOpenPreview?.(event.currentTarget);
              window.setTimeout(() => { void previewController.pin(); }, 80);
            }
          }}
        >
          <Columns2 size={13} aria-hidden="true" />
          <span>{t("inspectorPinPreviewPane")}</span>
        </button>
      </div>
    </div>
  );
}
