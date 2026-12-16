import { useState } from "react";
import { ArrowDown, ArrowUp, Plus, Trash2, Undo2 } from "lucide-react";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, buttonSubtle, inputSurface, cn } from "../../../utils/tw";
import { newRule, ruleModes, readTemplates, templateKey, RULE_LIMIT, ruleError, type RenameRule, type RuleMode, type SavedRules } from "./batchRenameRules";

type Props = {
  t: Translator;
  rules: RenameRule[];
  change: (rules: RenameRule[]) => void;
  undo?: () => void;
  disabled: boolean;
  initialFocus: React.RefObject<HTMLSelectElement | null>;
};

export function BatchRenameRulesEditor({ t, rules, change, undo, disabled, initialFocus }: Props) {
  const [saved, setSaved] = useState(readTemplates);
  const [name, setName] = useState("");
  const [failed, setFailed] = useState(false);
  const existing = saved.find(item => item.name === name.trim());

  function store(next: SavedRules[]) {
    try {
      localStorage.setItem(templateKey, JSON.stringify(next));
      setSaved(next);
      setFailed(false);
    } catch { setFailed(true); }
  }

  return <fieldset disabled={disabled} className="grid min-w-0 gap-2 text-sm">
    <div className="flex flex-wrap items-center gap-2">
      <button className={buttonSecondary} disabled={rules.length >= RULE_LIMIT} onClick={() => change([...rules, newRule("suffix")])}>
        <Plus size={14}/>{t("renameAdd")}
      </button>
      <button className={buttonSubtle} disabled={!undo} onClick={undo}><Undo2 size={14}/>{t("renameUndo")}</button>
      <select className={cn(inputSurface, "max-w-48")} aria-label={t("renameTemplates")} value="" onChange={event => {
        const item = saved.find(item => item.name === event.target.value);
        if (item) { setName(item.name); change(item.rules); }
      }}>
        <option disabled value="">{t("renameTemplates")} ({saved.length}/20)</option>
        {saved.map(item => <option key={item.name}>{item.name}</option>)}
      </select>
      <input className={cn(inputSurface, "max-w-44")} aria-label={t("renameTemplateName")} placeholder={t("renameTemplateName")}
        maxLength={60} value={name} onChange={e => setName(e.target.value)}/>
      <button className={buttonSecondary} disabled={!name.trim() || (!existing && saved.length >= 20) || rules.some(ruleError)}
        onClick={() => store([...saved.filter(item => item !== existing), { name: name.trim(), rules }])}>
        {t(existing ? "renameUpdate" : "renameSave")}
      </button>
      {existing && <button className={buttonSubtle} aria-label={t("renameDelete")} onClick={() => store(saved.filter(item => item !== existing))}>
        <Trash2 size={15}/>
      </button>}
      {failed && <span role="alert">{t("renameStorageFailed")}</span>}
    </div>
    {rules.map((rule, i) => {
      function update(next: RenameRule) {
        change(rules.map((r, j) => j === i ? next : r));
      }
      function move(to: number) {
        const next = rules.slice();
        next.splice(i, 1);
        next.splice(to, 0, rule);
        change(next);
      }
      function field(key: Exclude<keyof RenameRule, "mode">, label: Parameters<Translator>[0]) {
        const numeric = key !== "text" && key !== "replacement";
        return <label className={cn("grid min-w-0 flex-1 gap-1", numeric ? "basis-20" : "basis-36")}>
          {t(label)}
          <input className={cn(inputSurface, "min-w-0")} maxLength={numeric ? 9 : 120} inputMode={numeric ? "numeric" : "text"}
            value={rule[key]} onChange={event => update({ ...rule, [key]: event.target.value })}/>
        </label>;
      }
      const error = ruleError(rule);
      return <div key={i} className="flex flex-wrap items-end gap-2 rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)] p-2">
        <label className="grid min-w-0 gap-1">{i + 1} · {t("libraryBatchRenameMode")}
          <select ref={i === 0 ? initialFocus : undefined} className={cn(inputSurface, "min-w-0")} value={rule.mode}
            onChange={event => update(newRule(event.target.value as RuleMode))}>
            {Object.entries(ruleModes).map(([mode, label]) => <option key={mode} value={mode}>{t(label)}</option>)}
          </select>
        </label>
        {rule.mode === "number" && <>{field("text", "renamePrefix")}{field("start", "libraryBatchRenameStart")}
          {field("step", "renameStep")}{field("width", "libraryBatchRenameWidth")}</>}
        {rule.mode === "replace" && <>{field("text", "libraryBatchRenameFind")}{field("replacement", "libraryBatchRenameReplacement")}</>}
        {rule.mode === "regex" && <>{field("text", "libraryBatchRenamePattern")}{field("replacement", "renameCaptures")}</>}
        {["prefix", "suffix", "insert"].includes(rule.mode) && field("text", "renameText")}
        {["insert", "slice", "remove"].includes(rule.mode) && field("offset", "renameOffset")}
        {["slice", "remove"].includes(rule.mode) && field("count", "renameCount")}
        {rule.mode === "extension" && field("text", "renameExtensionHelp")}
        <div className="ml-auto flex gap-1">
          <button className={buttonSubtle} aria-label={t("renameUp") + " " + (i + 1)} disabled={!i} onClick={() => move(i - 1)}><ArrowUp size={15}/></button>
          <button className={buttonSubtle} aria-label={t("renameDown") + " " + (i + 1)} disabled={i === rules.length - 1} onClick={() => move(i + 1)}><ArrowDown size={15}/></button>
          <button className={buttonSubtle} aria-label={t("renameRemoveRule") + " " + (i + 1)} disabled={rules.length === 1}
            onClick={() => change(rules.filter((_, j) => i !== j))}><Trash2 size={15}/></button>
        </div>
        {error && <span className="w-full text-[var(--zc-danger-text)]" role="alert">{t(error)}</span>}
      </div>;
    })}
  </fieldset>;
}
