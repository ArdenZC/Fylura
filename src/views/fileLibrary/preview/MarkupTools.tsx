import { ArrowUpRight, Check, Crop, MousePointer2, Pencil, RotateCw, Square, Trash2, Type } from "lucide-react";
import { useState } from "react";
import type { Translator } from "../../../types/ui";
import type { ImageMark, MarkTool } from "./imageEdits";

const tools = [
  ["select", MousePointer2, "previewMarkSelect"],
  ["crop", Crop, "previewImageCrop"],
  ["arrow", ArrowUpRight, "previewImageArrow"],
  ["box", Square, "previewImageBox"],
  ["pen", Pencil, "previewImagePen"],
  ["text", Type, "previewImageText"],
] as const;
const colors = [
  ["#f65032", "previewImageCoral"],
  ["#ffc837", "previewImageGold"],
  ["#1482ea", "previewMarkBlue"],
  ["#00a487", "previewMarkGreen"],
  ["#ffffff", "previewImageWhite"],
  ["#17263a", "previewImageInk"],
] as const;

export type Tool = MarkTool | "select" | "crop";
const weights = [
  [0.55, "previewMarkThin"],
  [1, "previewMarkMedium"],
  [1.75, "previewMarkThick"],
] as const;
const ratios = [
  ["1:1", 1],
  ["4:3", 4 / 3],
  ["16:9", 16 / 9],
  ["9:16", 9 / 16],
] as const;
export const keys = new Map<string, Tool>([
  ["v", "select"],
  ["c", "crop"],
  ["a", "arrow"],
  ["b", "box"],
  ["p", "pen"],
  ["t", "text"],
]);

interface Props {
  t: Translator;
  tool: Tool;
  locked: boolean;
  full: boolean;
  crop: boolean;
  selected?: ImageMark;
  color: string;
  weight: number;
  label: string;
  ratio: number;
  choose: (tool: Tool) => void;
  style: (color: string, weight: number) => void;
  text: (s: string) => void;
  endText: () => void;
  remove: () => void;
  rotate: () => void;
  constrain: (n: number) => void;
  clear: () => void;
  apply: () => void;
}

export function MarkupTools({
  t,
  tool,
  locked,
  full,
  crop,
  selected,
  color,
  weight,
  label,
  ratio,
  choose,
  style,
  text,
  endText,
  remove,
  rotate,
  constrain,
  clear,
  apply,
}: Props) {
  const [draft, setDraft] = useState<string | null>(null);
  const note = selected?.kind === "text";
  return (
    <div className="zc-image-tools zc-mark-tools">
      <div className="zc-mark-group">
        <button
          disabled={locked || full || crop}
          onClick={rotate}
          title={t("previewImageRotate")}
          aria-label={t("previewImageRotate")}
        >
          <RotateCw />
          <span>{t("previewImageRotate")}</span>
        </button>
        {tools.map(([id, Icon, key]) => {
          const shortcut = Array.from(keys)
            .find(([, v]) => v === id)?.[0]
            .toUpperCase();
          return (
            <button
              key={id}
              disabled={locked || crop || (full && id !== "select")}
              title={t(key) + " (" + shortcut + ")"}
              aria-keyshortcuts={shortcut}
              aria-label={t(key)}
              aria-pressed={id === tool}
              onClick={() => choose(id)}
            >
              <Icon />
              <span>{t(key)}</span>
            </button>
          );
        })}
      </div>
      {tool === "crop" ? (
        <div className="zc-mark-group" role="group" aria-label={t("previewCropRatio")}>
          <button disabled={locked} aria-pressed={!ratio} onClick={() => constrain(0)}>
            {t("previewCropFree")}
          </button>
          {ratios.map(([name, r]) => (
            <button key={name} disabled={locked} aria-pressed={r === ratio} onClick={() => constrain(r)}>
              {name}
            </button>
          ))}
          {crop && (
            <>
              <button disabled={locked} onClick={clear}>
                {t("previewImageCancel")}
              </button>
              <button disabled={locked} className="zc-image-primary" onClick={apply}>
                <Check />
                {t("previewImageApply")}
              </button>
            </>
          )}
        </div>
      ) : (
        <>
          {(tool !== "select" || !!selected) && (
            <>
              <div className="zc-mark-group">
                {colors.map(([value, key]) => (
                  <button
                    className="zc-image-color"
                    key={value}
                    title={t(key)}
                    aria-label={t(key)}
                    aria-pressed={color === value}
                    disabled={locked}
                    onClick={() => style(value, weight)}
                  >
                    <span style={{ backgroundColor: value }} />
                  </button>
                ))}
              </div>
              <div className="zc-mark-group" role="group" aria-label={t("previewMarkSize")}>
                {weights.map(([w, key]) => (
                  <button
                    key={key}
                    className="zc-mark-weight"
                    title={t(key)}
                    disabled={locked}
                    aria-pressed={w === weight}
                    aria-label={t(key)}
                    onClick={() => style(color, w)}
                  >
                    <span style={{ width: Math.round(8 * w) }} />
                  </button>
                ))}
                {selected && (
                  <button
                    disabled={locked}
                    aria-label={t("previewMarkRemove")}
                    title={t("previewMarkRemove") + " (Delete)"}
                    onClick={remove}
                  >
                    <Trash2 />
                  </button>
                )}
              </div>
            </>
          )}
          {(tool === "text" || note) && (
            <input
              autoFocus={tool === "text"}
              maxLength={100}
              value={note ? (draft ?? selected.label) : label}
              disabled={locked}
              aria-label={t(note ? "previewMarkChangeText" : "previewImageLabel")}
              placeholder={t("previewImageLabel")}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  e.currentTarget.closest(".zc-image-editor")?.querySelector("canvas")?.focus();
                }
              }}
              onBlur={() => {
                setDraft(null);
                endText();
              }}
              onChange={(e) => {
                const next = e.target.value;
                if (note) setDraft(next);
                if (!note || next.trim()) text(next);
              }}
            />
          )}
        </>
      )}
    </div>
  );
}
