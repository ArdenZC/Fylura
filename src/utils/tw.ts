export type ClassValue = string | false | null | undefined;

export function cn(...values: ClassValue[]): string {
  return values.filter(Boolean).join(" ");
}

// Solid / Calm keeps focus, selection and primary action state visually
// separate. These helpers expose stable hooks so normal-mode presentation and
// the Forced Colors fallback stay canonical even when a control also carries a
// selected surface; V26 remains the structural interaction reference.
export const focusVisibleState = "zc-focus-visible focus-visible:outline-none";

export const selectedFocusVisibleState = "zc-selected-focus-visible focus-visible:outline-none";

export const primaryFocusVisibleState = "zc-primary-focus-visible focus-visible:outline-none";

export const dangerFocusVisibleState = "zc-danger-focus-visible focus-visible:outline-none";

export const warningFocusVisibleState = "zc-warning-focus-visible focus-visible:outline-none";

export const focusWithinSurface =
  "zc-focus-within focus-within:border-[var(--zc-primary)] focus-within:bg-[var(--zc-surface)] focus-within:shadow-none";

export const focusSurface =
  "zc-focus-active-surface bg-[var(--zc-focus-soft)] text-[var(--zc-focus)]";

export const selectedSurface =
  "zc-selected-surface bg-[var(--zc-surface-selected)] text-[var(--zc-text-primary)]";

export const selectedFocusSurface =
  "zc-selected-focus-surface bg-[var(--zc-selected-focus)] text-[var(--zc-text-primary)]";

const disabledState =
  "disabled:cursor-not-allowed disabled:border-[var(--zc-control-border)] disabled:bg-[var(--zc-surface-subtle)] disabled:text-[var(--zc-text-disabled)] disabled:shadow-none disabled:opacity-70 disabled:hover:border-[var(--zc-control-border)] disabled:hover:bg-[var(--zc-surface-subtle)] disabled:hover:text-[var(--zc-text-disabled)] disabled:hover:shadow-none";

const standardButtonBase = cn(
  "inline-flex min-h-10 items-center justify-center gap-2 px-4 py-2 text-sm font-medium transition-[background,border-color,box-shadow,color,opacity] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
  focusVisibleState,
  disabledState
);

const semanticButtonBase = cn(
  "inline-flex min-h-10 items-center justify-center gap-2 px-4 py-2 text-sm font-medium transition-[background,border-color,box-shadow,color,opacity] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
  disabledState
);

const iconButtonBase = cn(
  "inline-grid h-9 w-9 place-items-center rounded-[var(--zc-radius-control)] border bg-[var(--zc-surface)] text-[var(--zc-text-secondary)] shadow-sm transition-[background,border-color,box-shadow,color,opacity] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
  focusVisibleState,
  disabledState
);

const semanticIconButtonBase = cn(
  "inline-grid h-9 w-9 place-items-center rounded-[var(--zc-radius-control)] border bg-[var(--zc-surface)] text-[var(--zc-text-secondary)] shadow-sm transition-[background,border-color,box-shadow,color,opacity] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
  disabledState
);

export const canvasSurface =
  "bg-[var(--zc-canvas)] text-[var(--zc-text-primary)]";

export const contentSurface =
  "rounded-[var(--zc-radius-panel)] border border-[var(--zc-border-subtle)] bg-[var(--zc-surface-base)] text-[var(--zc-text-primary)]";

export const raisedSurface =
  "rounded-[var(--zc-radius-panel)] border border-[var(--zc-border-subtle)] bg-[var(--zc-surface-raised)] text-[var(--zc-text-primary)] shadow-[var(--zc-shadow-raised)]";

export const overlaySurface =
  "rounded-[var(--zc-radius-floating)] border border-[var(--zc-border-subtle)] bg-[var(--zc-surface-overlay)] text-[var(--zc-text-primary)] shadow-[var(--zc-shadow-float)]";

export const sidebarSurface =
  "border-[var(--zc-divider)] bg-[var(--zc-sidebar)] text-[var(--zc-text-primary)]";

export const titlebarSurface =
  "border-[var(--zc-divider)] bg-[var(--zc-titlebar)] text-[var(--zc-text-primary)]";

export const appPanel =
  "rounded-[var(--zc-radius-window)] border border-[var(--zc-border-subtle)] bg-[var(--zc-canvas-elevated)] text-[var(--zc-text-primary)] shadow-[var(--zc-shadow-raised)]";

export const contentPanel = contentSurface;

export const elevatedPanel = overlaySurface;

export const softPanel =
  "rounded-[var(--zc-radius-panel)] border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] text-[var(--zc-text-primary)]";

export const toolbarSurface = cn(raisedSurface, "px-3 py-2");

export const scopeBarSurface =
  "rounded-[var(--zc-radius-field)] border border-[var(--zc-border)] bg-[var(--zc-surface-subtle)] px-3 py-2 text-sm text-[var(--zc-text-primary)]";

export const dangerSurface =
  "rounded-[var(--zc-radius-field)] border border-[var(--zc-danger-border)] bg-[var(--zc-danger-soft)] px-3 py-2 text-[var(--zc-danger-text)]";

export const warningSurface =
  "rounded-[var(--zc-radius-field)] border border-[var(--zc-warning-border)] bg-[var(--zc-warning-soft)] px-3 py-2 text-[var(--zc-warning-text)]";

export const infoSurface =
  "rounded-[var(--zc-radius-field)] border border-[var(--zc-info-border)] bg-[var(--zc-info-soft)] px-3 py-2 text-[var(--zc-info-text)]";

export const successSurface =
  "rounded-[var(--zc-radius-field)] border border-[var(--zc-success-border)] bg-[var(--zc-success-soft)] px-3 py-2 text-[var(--zc-success-text)]";

export const buttonDefault = cn(
  standardButtonBase,
  "rounded-[var(--zc-radius-control)] border border-[var(--zc-control-border)] bg-[var(--zc-surface-base)] text-[var(--zc-text-primary)] shadow-sm enabled:hover:border-[var(--zc-control-border-hover)] enabled:hover:bg-[var(--zc-surface-hover)]"
);

export const buttonPrimary = cn(
  semanticButtonBase,
  primaryFocusVisibleState,
  "rounded-[var(--zc-radius-control)] border border-[var(--zc-primary)] bg-[var(--zc-primary)] text-[var(--zc-primary-contrast)] shadow-sm enabled:hover:border-[var(--zc-primary-hover)] enabled:hover:bg-[var(--zc-primary-hover)] enabled:active:border-[var(--zc-primary-pressed)] enabled:active:bg-[var(--zc-primary-pressed)]"
);

export const buttonDanger = cn(
  semanticButtonBase,
  dangerFocusVisibleState,
  "rounded-[var(--zc-radius-control)] border border-[var(--zc-danger-border)] bg-[var(--zc-danger-soft)] text-[var(--zc-danger-text)] enabled:hover:border-[var(--zc-danger)] enabled:hover:bg-[var(--zc-danger-soft)]"
);

export const buttonWarning = cn(
  semanticButtonBase,
  warningFocusVisibleState,
  "rounded-[var(--zc-radius-control)] border border-[var(--zc-warning-border)] bg-[var(--zc-warning-soft)] text-[var(--zc-warning-text)] enabled:hover:border-[var(--zc-warning)] enabled:hover:bg-[var(--zc-warning-soft)]"
);

export const buttonSecondary = buttonDefault;

export const buttonGhost = cn(
  standardButtonBase,
  "rounded-[var(--zc-radius-control)] border border-transparent bg-transparent text-[var(--zc-text-secondary)] enabled:hover:bg-[var(--zc-surface-hover)] enabled:hover:text-[var(--zc-text-primary)]"
);

export const buttonSubtle = cn(
  standardButtonBase,
  "rounded-[var(--zc-radius-control)] border border-[var(--zc-control-border)] bg-[var(--zc-surface-subtle)] text-[var(--zc-text-secondary)] enabled:hover:border-[var(--zc-control-border-hover)] enabled:hover:bg-[var(--zc-surface-hover)] enabled:hover:text-[var(--zc-text-primary)]"
);

export const buttonIcon = cn(
  iconButtonBase,
  "border-[var(--zc-control-border)] enabled:hover:border-[var(--zc-control-border-hover)] enabled:hover:bg-[var(--zc-surface-hover)] enabled:hover:text-[var(--zc-text-primary)]"
);

export const buttonIconDanger = cn(
  semanticIconButtonBase,
  dangerFocusVisibleState,
  "border-[var(--zc-control-border)] enabled:hover:border-[var(--zc-danger-border)] enabled:hover:bg-[var(--zc-danger-soft)] enabled:hover:text-[var(--zc-danger-text)]"
);

export const buttonPill = cn(
  standardButtonBase,
  "rounded-full border border-[var(--zc-control-border)] bg-[var(--zc-surface)] text-[var(--zc-text-primary)] shadow-sm enabled:hover:border-[var(--zc-control-border-hover)] enabled:hover:bg-[var(--zc-surface-hover)]"
);

export const inputSurface =
  "min-h-10 rounded-[var(--zc-radius-field)] border border-[var(--zc-control-border)] bg-[var(--zc-surface)] px-3 text-sm text-[var(--zc-text-primary)] outline-none transition-[background,border-color,box-shadow] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)] placeholder:text-[var(--zc-text-tertiary)] hover:border-[var(--zc-control-border-hover)] focus:border-[var(--zc-primary)] focus:bg-[var(--zc-surface)] focus:shadow-none focus-visible:outline-none";

export const selectSurface = cn(inputSurface, "appearance-none pr-8");

export const sectionTitle =
  "mb-4 flex items-start justify-between gap-4 [&_h2]:m-0 [&_h2]:text-lg [&_h2]:font-semibold [&_p]:mt-1 [&_p]:text-sm [&_p]:text-[var(--zc-text-secondary)]";

export const emptyState =
  "flex min-h-28 items-center justify-center rounded-[var(--zc-radius-row)] border border-dashed border-[var(--zc-border)] bg-[var(--zc-surface-subtle)] px-4 py-6 text-center text-sm text-[var(--zc-text-secondary)]";

export const virtualList = "relative overflow-auto overscroll-contain";
export const virtualSpacer = "relative w-full";
export const virtualRow = "absolute left-0 top-0 w-full";

export const statusToast =
  "mb-3 rounded-[var(--zc-radius-field)] border border-[var(--zc-border-subtle)] bg-[var(--zc-surface-overlay)] px-4 py-3 text-sm text-[var(--zc-text-secondary)] shadow-[var(--zc-shadow-raised)]";

export function toastTone(type: "success" | "error" | "info"): string {
  if (type === "success") return "border-l-4 border-l-[var(--zc-success)]";
  if (type === "error") return "border-l-4 border-l-[var(--zc-danger)] bg-[var(--zc-danger-soft)] text-[var(--zc-danger-text)]";
  return "border-l-4 border-l-[var(--zc-info)]";
}

export function toneClasses(tone: string): string {
  if (tone === "red") return "border-[var(--zc-danger-border)] bg-[var(--zc-danger-soft)] text-[var(--zc-danger-text)]";
  if (tone === "purple") return "border-[var(--zc-purple-border)] bg-[var(--zc-purple-soft)] text-[var(--zc-purple-text)]";
  if (tone === "green") return "border-[var(--zc-success-border)] bg-[var(--zc-success-soft)] text-[var(--zc-success-text)]";
  if (tone === "amber") return "border-[var(--zc-warning-border)] bg-[var(--zc-warning-soft)] text-[var(--zc-warning-text)]";
  if (tone === "slate") return "border-[var(--zc-neutral-border)] bg-[var(--zc-neutral-soft)] text-[var(--zc-neutral-text)]";
  return "border-[var(--zc-info-border)] bg-[var(--zc-info-soft)] text-[var(--zc-info-text)]";
}
