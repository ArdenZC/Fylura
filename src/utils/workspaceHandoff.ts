/**
 * 视图间纯 UI 范围预填信号（不构成第二权威，不跳过任何预览/同意/确认门禁）。
 * 用于从「文件」工作区点击整理/清理入口时将当前目录路径带入目标工作区输入框。
 */
export const ORGANIZE_SCOPE_HANDOFF_EVENT = "fylura:organize-scope-handoff";
export const CLEANUP_SCOPE_HANDOFF_EVENT = "fylura:cleanup-scope-handoff";

let pendingOrganizeFolder: string | null = null;
let pendingCleanupFolder: string | null = null;

export function requestOrganizeScopeHandoff(folderPath: string | null | undefined) {
  const trimmed = folderPath?.trim() ?? "";
  if (!trimmed) return;
  pendingOrganizeFolder = trimmed;
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent<string>(ORGANIZE_SCOPE_HANDOFF_EVENT, { detail: trimmed }));
  }
}

export function consumeOrganizeScopeHandoff(): string | null {
  const next = pendingOrganizeFolder;
  pendingOrganizeFolder = null;
  return next;
}

export function requestCleanupScopeHandoff(folderPath: string | null | undefined) {
  const trimmed = folderPath?.trim() ?? "";
  if (!trimmed) return;
  pendingCleanupFolder = trimmed;
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent<string>(CLEANUP_SCOPE_HANDOFF_EVENT, { detail: trimmed }));
  }
}

export function consumeCleanupScopeHandoff(): string | null {
  const next = pendingCleanupFolder;
  pendingCleanupFolder = null;
  return next;
}
