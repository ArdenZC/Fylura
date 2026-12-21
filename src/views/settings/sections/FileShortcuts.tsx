import { useState } from "react";
import { useCommandContext, useI18nContext, useSettingsContext } from "../../../contexts/AppContexts";
import { acceleratorFromKeyboardEvent, builtInFileKeys, fileShortcutLabel, FILE_SHORTCUTS, formatHotkeyLabel, shortcutConflict, type FileShortcut } from "../../../utils/hotkeys";
import { buttonDefault, buttonSecondary } from "../../../utils/tw";
import { quietText } from "../../shared/ui";
import { SettingsRow } from "../components/SettingsPrimitives";

export const shortcutMessages = {
  en: {
    title: "Files shortcuts", hint: "Built-in shortcuts remain available. Choose Change, then press Ctrl or ⌘ and a letter. Shift is optional. Esc cancels.",
    reserved: "This combination is reserved or unsupported.", conflict: "Already assigned to", reset: "Reset",
    failed: "Could not save the shortcut."
  },
  zh: {
    title: "文件快捷键", hint: "内置快捷键始终可用。选择更改后按 Ctrl 或 ⌘ 和字母，可加 Shift。按 Esc 取消。",
    reserved: "该组合键已保留或不支持。", conflict: "已分配给", reset: "重置",
    failed: "无法保存快捷键。"
  }
};

export function FileShortcuts() {
  const { language, t } = useI18nContext();
  const { platform } = useCommandContext();
  const { settings, isLoadingSettings, updateSettings } = useSettingsContext();
  const [recording, record] = useState<FileShortcut | null>(null);
  const [saving, setSaving] = useState(false);
  const [message, announce] = useState("");
  const copy = shortcutMessages[language];
  const labels = {
    folderFilterShortcut: t("settingsFolderFilterShortcut"),
    newTabShortcut: t("wbNewTab"),
    closeTabShortcut: t("wbCloseTab"),
    copyShortcut: language === "zh" ? "复制" : "Copy",
    cutShortcut: language === "zh" ? "剪切" : "Cut",
    pasteShortcut: language === "zh" ? "粘贴" : "Paste",
    renameShortcut: language === "zh" ? "重命名 / 批量重命名" : "Rename / batch rename",
    basketShortcut: language === "zh" ? "添加至收集篮" : "Add to basket",
    backShortcut: language === "zh" ? "后退" : "Go back",
    forwardShortcut: language === "zh" ? "前进" : "Go forward",
    previewShortcut: language === "zh" ? "预览所选文件" : "Preview selection",
    paneShortcut: language === "zh" ? "下一窗格" : "Next pane",
    compareShortcut: language === "zh" ? "比较文件夹（双窗格）" : "Compare folders (two panes)",
    searchHotkey: t("searchHotkey")
  };

  async function apply(action: FileShortcut, next: string) {
    if (next === builtInFileKeys[action]) next = "";
    const conflict = shortcutConflict(action, next, settings, platform);
    if (conflict) {
      announce(conflict === "reserved" ? copy.reserved : [copy.conflict, labels[conflict]].join(" "));
      return;
    }
    record(null);
    setSaving(true);
    try {
      const saved = await updateSettings({ [action]: next });
      announce(saved[action] === next ? t("hotkeySaved") : copy.failed);
    } catch {
      announce(copy.failed);
    } finally {
      setSaving(false);
    }
  }

  return <fieldset className="settings-file-shortcuts min-w-0">
    <legend className="font-medium">{copy.title}</legend>
    <p className={quietText}>{copy.hint}</p>
    {(Object.keys(FILE_SHORTCUTS) as FileShortcut[]).map(action => {
      const value = settings[action] ?? FILE_SHORTCUTS[action];
      const active = recording === action;
      const fixed = builtInFileKeys[action];
      const fixedLabel = fileShortcutLabel(action, platform);
      const customLabel = value && formatHotkeyLabel(value, platform);
      const keywords = [labels[action] + (language === "zh" ? "快捷键" : " shortcut")];
      for (const key of [fixedLabel, customLabel]) {
        if (key) keywords.push(key, key.replaceAll(" ", "+"));
      }
      return <SettingsRow key={action} label={labels[action]} searchKeywords={keywords.join(" ")}>
        <div className="flex flex-wrap items-center gap-2">
          {fixedLabel && <kbd>{fixedLabel}</kbd>}
          {(!fixed || value) && <kbd>{customLabel || (language === "zh" ? "未设置" : "Unassigned")}</kbd>}
          <button id={`settings-search-${action}`} type="button" className={buttonSecondary} aria-pressed={active}
            aria-label={[active ? t("cancel") : t("changeHotkey"), labels[action]].join(" ")}
            aria-disabled={saving || isLoadingSettings}
            onBlur={() => record(null)}
            onClick={() => {
              if (saving || isLoadingSettings) return;
              announce("");
              record(active ? null : action);
            }}
            onKeyDown={event => {
              if (!active || event.key === "Tab") return;
              event.stopPropagation();
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              event.preventDefault();
              if (event.repeat || ["Meta", "Control", "Shift", "Alt"].includes(event.key)) return;
              if (event.key === "Escape") { record(null); announce(""); return; }
              const next = acceleratorFromKeyboardEvent(event, platform);
              if (next) void apply(action, next);
              else announce(copy.reserved);
            }}>
            {active ? t("hotkeyCaptureTitle") : t("changeHotkey")}
          </button>
          <button type="button" className={buttonDefault} aria-label={[copy.reset, labels[action]].join(" ")}
            disabled={saving || isLoadingSettings || value === FILE_SHORTCUTS[action]}
            onClick={() => void apply(action, FILE_SHORTCUTS[action])}>{copy.reset}</button>
        </div>
      </SettingsRow>;
    })}
    <div role="status" className={quietText}>{message}</div>
  </fieldset>;
}
