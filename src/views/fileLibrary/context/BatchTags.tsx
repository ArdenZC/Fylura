import { useState } from "react";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, inputSurface } from "../../../utils/tw";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { getAllBrowseTags, resolveBrowseTagLabel, updateBrowseMarks, useBrowsePersonalMarksSnapshot, type MarkTarget } from "./browsePersonalMarksStore";
import { useMarkTargets } from "./useMarkTargets";

export function BatchTags({ entries, t }: { entries: readonly BrowsePresentationEntry[]; t: Translator }) {
  const valid = entries.length >= 2 && entries.length <= 128 && entries.every(entry => entry.entryKind === "file");
  const targets = useMarkTargets(valid ? entries : []);
  const marks = useBrowsePersonalMarksSnapshot();
  const [id, setId] = useState("design");
  const [error, setError] = useState(false);
  if (!valid || !targets) return <p role="status">{t(valid ? "libraryLoadingResults" : "markBatch")}</p>;
  const files = targets.filter((target): target is MarkTarget => !!target);
  if (files.length !== entries.length) return <p role="status">{t("markUnavailable")}</p>;
  const tags = getAllBrowseTags();
  const selected = tags.find(tag => tag.id === id) ?? tags[0];
  const count = files.filter(file => marks[file.key]?.tagIds.includes(selected.id)).length;
  function apply(add: boolean) {
    try {
      updateBrowseMarks(files, ({ tagIds }) => ({
        tagIds: add ? [...new Set([...tagIds, selected.id])] : tagIds.filter(item => item !== selected.id)
      }));
      setError(false);
    } catch { setError(true); }
  }
  return <div className="grid min-w-0 gap-2 text-sm" data-batch-tags>
    <label>{t("inspectorTagsLabel")} <span role="status">{count} / {files.length}</span>
      <select className={inputSurface} value={selected.id} onChange={event => setId(event.target.value)}>
        {tags.map(tag => <option key={tag.id} value={tag.id}>{resolveBrowseTagLabel(tag, t)}</option>)}
      </select>
    </label>
    <div className="flex flex-wrap gap-2">
      <button className={buttonSecondary} disabled={count === files.length} onClick={() => apply(true)}>{t("inspectorAddTag")}</button>
      <button className={buttonSecondary} disabled={!count} onClick={() => apply(false)}>{t("fmRemove")}</button>
    </div>
    {error && <p role="alert">{t("markSaveError")}</p>}
  </div>;
}
