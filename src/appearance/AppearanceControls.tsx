import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, ImagePlus, X } from "lucide-react";
import { useAppStore } from "../store/useAppStore";
import type { Translator } from "../types/ui";
import { defaults, presets, useAppearance, type Appearance } from "./preferences";
import { importPhoto, removePhoto, usePhoto } from "./wallpaper";

const labels = ["glassDawn", "glassBay", "glassDusk", "glassRidge", "glassOcean", "glassAurora", "glassMist", "glassGraphite"] as const;

function Options<T extends string>({ label, value, items, change }: {
  label: string;
  value: T;
  items: [T, string][];
  change: (key: T) => void;
}) {
  return <div className="ap-line">
    <span>{label}</span>
    <div className="ap-select" role="group" aria-label={label}>
      {items.map(([key, name]) => (
        <button type="button" key={key} aria-pressed={key === value} onClick={() => change(key)}>{name}</button>
      ))}
    </div>
  </div>;
}

export function AppearanceControls({ t, quick = false }: { t: Translator; quick?: boolean }) {
  const { value: p, update, unsaved } = useAppearance();
  const photo = usePhoto();
  const [failed, setFailed] = useState(false);
  const upload = useRef<HTMLInputElement>(null);
  const theme = useAppStore(s => s.theme);
  const density = useAppStore(s => s.density);
  const setTheme = useAppStore(s => s.setTheme);
  const setDensity = useAppStore(s => s.setDensity);

  function range(key: "clarity" | "blur" | "zoom" | "x" | "y", label: string, min = 0, max = 100) {
    return <label className="ap-range">
      {label}
      <input type="range" min={min} max={max} value={p[key]} onChange={e => update({ [key]: e.target.valueAsNumber })} />
      <span>{p[key]}{key === "blur" ? " px" : "%"}</span>
    </label>;
  }

  function background(value: Appearance["background"]) {
    update({ background: value });
  }

  return <div className="ap-controls">
    <Options label={t("glassStyle")} value={p.style} items={[["liquid", t("glassLiquid")], ["classic", t("glassClassic")]]} change={style => update({ style })} />
    {quick && <Options label={t("appearance")} value={theme} change={setTheme} items={[
      ["system", t("systemTheme")], ["light", t("lightTheme")], ["dark", t("darkTheme")]
    ]} />}
    <div className="ap-line">
      <strong>{t("glassBackground")}</strong>
      <button type="button" className="ap-link" disabled={photo.busy} onClick={() => upload.current?.click()}>
        <ImagePlus size={15} />{t("glassImport")}
      </button>
      <input hidden type="file" ref={upload} accept="image/jpeg,image/png,image/webp,image/avif"
        onChange={async e => {
          const file = e.target.files?.[0];
          e.target.value = "";
          if (!file) return;
          const ok = await importPhoto(file);
          setFailed(!ok);
          if (ok) background("photo");
        }} />
    </div>
    <div className="ap-walls">
      {presets.map((name, i) => (
        <button type="button" key={name} aria-pressed={p.background === name} title={t(labels[i])} onClick={() => background(name)}>
          <span data-wallpaper={name}>{p.background === name && <Check size={16} />}</span>
          <span>{t(labels[i])}</span>
        </button>
      ))}
    </div>
    <div className="ap-sources">
      <button type="button" aria-pressed={p.background === "default"} onClick={() => background("default")}>{t("glassDefault")}</button>
      <button type="button" aria-pressed={p.background === "solid"} onClick={() => background("solid")}>{t("glassSolid")}</button>
      <input type="color" aria-label={t("glassSolid")} value={p.color} onChange={e => update({ color: e.target.value, background: "solid" })} />
      {photo.url && <button type="button" aria-pressed={p.background === "photo"} onClick={() => background("photo")}>{t("glassPhoto")}</button>}
      {(photo.url || photo.failed) && <button type="button" disabled={photo.busy} onClick={() => {
        if (removePhoto() && p.background === "photo") background("default");
      }}>{t("glassRemove")}</button>}
    </div>
    <small>{t("glassNote")}</small>
    {(failed || photo.failed) && <span role="alert">{t("glassError")}</span>}
    {unsaved && <span role="alert">{t("glassUnsaved")}</span>}
    {range("clarity", t("glassClarity"))}
    {range("blur", t("glassBlur"), 0, 32)}
    <details open={!quick}>
      <summary>{t("glassMore")} <ChevronDown size={14} /></summary>
      <div className="ap-controls">
        <Options label={t("glassFit")} value={p.fit} change={fit => update({ fit })} items={[
          ["cover", t("glassCover")], ["contain", t("glassContain")], ["center", t("glassCenter")]
        ]} />
        {range("zoom", t("glassZoom"), 100, 180)}
        {range("x", t("glassX"))}
        {range("y", t("glassY"))}
        <Options label={t("glassTint")} value={p.tint} change={tint => update({ tint })} items={[["auto", t("glassAuto")], ["fixed", t("glassFixed")]]} />
        <Options label={t("glassMotion")} value={p.motion} change={motion => update({ motion })} items={[
          ["full", t("glassFull")], ["light", t("glassLight")], ["off", t("glassOff")]
        ]} />
        <Options label={t("glassProtection")} value={p.reduceTransparency ? "opaque" : "auto"} change={key => update({ reduceTransparency: key === "opaque" })}
          items={[["auto", t("glassSafe")], ["opaque", t("glassOpaque")]]} />
        {quick && <Options label={t("density")} value={density} change={setDensity} items={[["default", t("densityDefault")], ["compact", t("densityCompact")]]} />}
        <button type="button" className="ap-link" onClick={() => {
          update(defaults);
          setTheme("system");
          setDensity("default");
        }}>{t("glassReset")}</button>
      </div>
    </details>
  </div>;
}

export function AppearanceButton({ t }: { t: Translator }) {
  const panel = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" className="ap-trigger" title={t("glassStudio")} aria-label={t("glassStudio")}
      aria-expanded={open} aria-haspopup="dialog" onClick={() => { panel.current?.showModal(); setOpen(true); }}>
      <i aria-hidden="true" /><span>{t("glassStudio")}</span>
    </button>
    {typeof document !== "undefined" && createPortal(
      <dialog className="ap-dialog" ref={panel} aria-label={t("glassStudio")} onClose={() => setOpen(false)} onKeyDown={e => e.stopPropagation()}
        onClick={e => { if (e.target === e.currentTarget) e.currentTarget.close(); }}>
        <div className="ap-inner">
          <div className="ap-line">
            <strong>{t("glassStudio")}</strong>
            <button type="button" aria-label={t("glassClose")} onClick={() => panel.current?.close()}><X size={17} /></button>
          </div>
          {open && <AppearanceControls t={t} quick />}
        </div>
      </dialog>, document.body)}
  </>;
}
