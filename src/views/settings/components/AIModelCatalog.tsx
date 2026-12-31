import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { tauriApi } from "../../../api/tauriApi";
import type { AIProviderPreset, AISettings } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { buttonSecondary } from "../../../utils/tw";
import { SettingsInlineMessage, SettingsSelect, SettingsSwitch } from "./SettingsPrimitives";

// One saved service is active at a time. Keep no keys or model lists across
// mounts, and limit automatic attempts (including failures) across navigation.
const AUTO_REFRESH_INTERVAL = 5 * 60_000;
let lastAutomatic: { source: string; time: number } | undefined;

function sourceFor(settings: AISettings) {
  return JSON.stringify([
    settings.provider, settings.preset, settings.activeCustomProfileId ?? null,
    settings.baseUrl, settings.chatPath, settings.modelsPath ?? null
  ]);
}

export function canAutoRefreshModels(draft: AISettings, saved: AISettings | null) {
  if (!saved?.enabled || !draft.enabled || saved.autoRefreshModels === false || draft.autoRefreshModels === false
    || !saved.modelsPath?.trim() || sourceFor(saved) !== sourceFor(draft)
    || draft.apiKey || saved.apiKey || (draft.apiKeyAction ?? "preserve") !== "preserve") return false;
  try {
    const url = new URL(saved.baseUrl);
    if (url.username || url.password || url.search || url.hash || !["http:", "https:"].includes(url.protocol)) return false;
    const local = ["127.0.0.1", "localhost", "[::1]"].includes(url.hostname);
    if (saved.provider === "ollama") return local;
    return Boolean(saved.apiKeyConfigured) && (url.protocol === "https:" || local);
  } catch {
    return false;
  }
}

type Props = {
  active: boolean;
  draft: AISettings;
  saved: AISettings | null;
  preset?: AIProviderPreset;
  normalize: (draft: AISettings) => AISettings;
  onChange: (partial: Partial<AISettings>) => void;
  t: Translator;
};

export function AIModelCatalog({ active, draft, saved, preset, normalize, onChange, t }: Props) {
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState<"idle" | "loading" | "loaded" | "failed">("idle");
  const request = useRef(0);
  const source = sourceFor(draft);
  const canRefresh = Boolean(draft.baseUrl.trim() && (draft.provider === "ollama" || draft.modelsPath?.trim() || preset?.modelsPath));
  useLayoutEffect(() => {
    setModels([]);
    setStatus("idle");
    return () => { request.current++; };
  }, [source, draft.enabled, draft.apiKey, draft.apiKeyAction, saved]);

  async function refresh(snapshot: AISettings, automatic: boolean) {
    const current = ++request.current;
    setStatus("loading");
    try {
      const result = await tauriApi.listAIModels(snapshot, automatic);
      if (request.current !== current) return;
      const discovered = result.filter((model) => model.discovered && model.id).map((model) => model.id);
      setModels([...new Set(discovered)]);
      setStatus("loaded");
    } catch {
      // Provider errors can contain sensitive response text. Keep the last
      // known suggestions and expose only a localized status in settings.
      if (request.current === current) setStatus("failed");
    }
  }

  useEffect(() => {
    if (!active || !saved || !canAutoRefreshModels(draft, saved)) return;
    // React StrictMode may immediately dispose the first mount.
    let disposed = false;
    queueMicrotask(() => {
      if (disposed) return;
      const time = Date.now();
      if (lastAutomatic?.source === source && time - lastAutomatic.time < AUTO_REFRESH_INTERVAL) return;
      lastAutomatic = { source, time };
      void refresh(saved, true);
    });
    return () => { disposed = true; };
    // Only entering this section or reading back a saved configuration may
    // start automatic discovery. Editing a draft must never send a request.
  }, [active, saved]);

  const discovered = new Set(models);
  const ids = new Set([...models, ...(preset?.suggestedModels ?? []), preset?.defaultModel ?? ""]);
  ids.delete("");
  const options = Array.from(ids, (id) => {
    const label = discovered.has(id)
      ? t(draft.provider === "ollama" ? "aiModelLocal" : "aiModelDiscovered")
      : t("aiModelBuiltIn");
    return { value: id, label: `${id} · ${label}` };
  });
  if (!ids.has(draft.model)) options.unshift({ value: draft.model, label: draft.model || t("aiModelOptions") });
  return (
    <>
      <datalist id="settings-ai-model-suggestions">
        {options.map((option) => <option key={option.value} value={option.value} />)}
      </datalist>
      {ids.size > 0 ? (
        <SettingsSelect
          id="settings-ai-model-options"
          label={t("aiModelOptions")}
          value={draft.model}
          options={options}
          disabled={!draft.enabled}
          onChange={(model) => onChange({ model })}
        />
      ) : null}
      <SettingsSwitch
        id="settings-ai-auto-refresh-models"
        label={t("aiModelRefreshAuto")}
        description={t("aiModelRefreshAutoDesc")}
        checked={draft.autoRefreshModels ?? true}
        disabled={!draft.enabled}
        onChange={(autoRefreshModels) => onChange({ autoRefreshModels })}
      />
      <div className="flex flex-wrap items-center justify-end gap-2 py-3">
        {!canRefresh && draft.enabled && draft.baseUrl.trim() ? (
          <SettingsInlineMessage>{t("aiModelRefreshUnavailable")}</SettingsInlineMessage>
        ) : null}
        {status === "loaded" || status === "failed" ? (
          <SettingsInlineMessage tone={status === "failed" ? "warning" : "info"} role="status">
            {status === "failed" ? t("aiModelDiscoveryFailed") : t("aiModelsLoaded").replace("{count}", String(models.length))}
          </SettingsInlineMessage>
        ) : null}
        <button id="settings-ai-refresh-models" type="button" className={buttonSecondary}
          disabled={!draft.enabled || !canRefresh || status === "loading"}
          onClick={() => void refresh(normalize(draft), false)}>
          {status === "loading" ? t("aiDiscoveringModels") : t("aiRefreshModels")}
        </button>
      </div>
    </>
  );
}
