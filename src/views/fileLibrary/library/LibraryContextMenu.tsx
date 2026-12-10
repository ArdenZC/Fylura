import { useEffect, useRef, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { playOverlayEnter, playOverlayExit } from "../../../utils/motion";
import type { FileLibrarySummary } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { cn, focusVisibleState } from "../../../utils/tw";
import { libraryRevealLabel } from "../presentation/fileLibraryPresentation";

export interface LibraryContextMenuState {
  file: FileLibrarySummary;
  x: number;
  y: number;
  restoreFocusElement: HTMLElement | null;
}

export interface FileLibraryContextMenuItem {
  label: string;
  action: (trigger: HTMLElement | null) => void;
  disabled?: boolean;
  title?: string;
  shortcut?: string;
  dividerBefore?: boolean;
  danger?: boolean;
}

export function libraryTransferMenuItems({
  t,
  closeContextMenu,
  requestAction,
}: {
  t: Translator;
  closeContextMenu: (reason?: "action" | "dialog-handoff") => void;
  requestAction: (action: "copy" | "cut" | "paste" | "basket") => void;
}): FileLibraryContextMenuItem[] {
  const shortcuts: Record<"copy" | "cut" | "paste" | "basket", string | undefined> = {
    copy: "Ctrl+C",
    cut: "Ctrl+X",
    paste: "Ctrl+V",
    basket: undefined
  };
  return (["copy", "cut", "paste", "basket"] as const).map((action) => {
    return {
      label: t(action === "basket" ? "fmAddBasket" : action === "copy" ? "fmCopy" : action === "cut" ? "fmCut" : "fmPaste"),
      shortcut: shortcuts[action],
      action: () => {
        closeContextMenu(action === "paste" ? "dialog-handoff" : "action");
        requestAction(action);
      },
    };
  });
}

export function FileLibraryContextMenu({
  x,
  y,
  title,
  ariaLabel,
  items,
  closing = false,
  onClose
}: {
  x: number;
  y: number;
  title: string;
  ariaLabel: string;
  items: readonly FileLibraryContextMenuItem[];
  closing?: boolean;
  onClose: (reason?: "escape") => void;
}) {
  const itemRefs = useRef<HTMLButtonElement[]>([]);
  const menuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const menu = menuRef.current;
    if (menu && typeof window !== "undefined") {
      const rect = menu.getBoundingClientRect();
      const vw = Math.max(window.innerWidth || 0, 320);
      const vh = Math.max(window.innerHeight || 0, 240);
      const clampedLeft = Math.max(8, Math.min(x, vw - rect.width - 10));
      const clampedTop = Math.max(8, Math.min(y, vh - rect.height - 10));
      menu.style.left = `${clampedLeft}px`;
      menu.style.top = `${clampedTop}px`;
      menu.style.maxHeight = `${Math.max(160, vh - 16)}px`;
    }
    itemRefs.current.find((item) => item && !item.disabled)?.focus();
    const above = y > window.innerHeight / 2;
    const originX = x > window.innerWidth / 2 ? "right" : "left";
    playOverlayEnter(menu, "menu", { above, origin: `${originX} ${above ? "bottom" : "top"}` });
  }, [x, y]);

  useEffect(() => {
    if (!closing) return;
    void playOverlayExit(menuRef.current, "menu");
  }, [closing]);

  function handleKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const focusable = itemRefs.current.filter((item): item is HTMLButtonElement => Boolean(item && !item.disabled));
    const activeIndex = focusable.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "Escape") {
      event.preventDefault();
      onClose("escape");
      return;
    }
    if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      if (!focusable.length) return;
      const nextIndex = event.key === "Home"
        ? 0
        : event.key === "End"
          ? focusable.length - 1
          : event.key === "ArrowDown"
            ? (activeIndex + 1 + focusable.length) % focusable.length
            : (activeIndex - 1 + focusable.length) % focusable.length;
      focusable[nextIndex]?.focus();
      return;
    }
    if (event.key === "Tab") {
      event.preventDefault();
      if (focusable.length) {
        focusable[(activeIndex + (event.shiftKey ? -1 : 1) + focusable.length) % focusable.length]?.focus();
      }
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (activeIndex >= 0) {
        const itemIndex = itemRefs.current.indexOf(focusable[activeIndex]);
        items[itemIndex]?.action(focusable[activeIndex] ?? null);
      }
    }
  }

  const menu = (
    <div
      ref={menuRef}
      data-context-menu
      data-closing={closing ? "true" : undefined}
      aria-hidden={closing ? true : undefined}
      inert={closing ? true : undefined}
      className="zc-context-menu fixed z-50 grid max-h-screen min-w-48 gap-0.5 overflow-y-auto overscroll-contain rounded-[11px] border border-[var(--zc-border-strong)] bg-[color-mix(in_srgb,var(--zc-surface-overlay)_90%,transparent)] p-1.5 shadow-[0_18px_42px_rgba(15,23,42,0.18),0_2px_8px_rgba(15,23,42,0.06)] backdrop-blur-xl"
      style={{ left: x, top: y, maxHeight: "calc(100vh - 16px)" }}
      role="menu"
      aria-label={ariaLabel}
      tabIndex={-1}
      onKeyDown={handleKeyDown}
      onPointerDown={(event) => event.stopPropagation()}
    >
      <p className="mb-0.5 truncate border-b border-[var(--zc-divider)] px-2.5 pb-1.5 pt-0.5 text-[11px] font-medium text-[var(--zc-text-tertiary)]" title={title}>
        {title}
      </p>
      {items.map((item, index) => (
        <div key={`${item.label}-${index}`} className="contents">
          {item.dividerBefore && index > 0 ? (
            <div role="separator" className="my-1 h-px bg-[var(--zc-divider)]" />
          ) : null}
          <button
            ref={(element) => {
              if (element) itemRefs.current[index] = element;
            }}
            type="button"
            role="menuitem"
            disabled={item.disabled}
            title={item.title}
            data-shortcut={item.shortcut}
            className={cn(
              "zc-context-menuitem flex h-[27px] min-h-[27px] items-center justify-between gap-4 rounded-[6px] px-2.5 text-left text-[12.5px] font-normal",
              item.danger ? "text-[var(--zc-danger-text)]" : "text-[var(--zc-text-primary)]",
              "hover:bg-[var(--zc-primary)] hover:text-white",
              "focus:bg-[var(--zc-primary)] focus:text-white focus:outline-none",
              "disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-[var(--zc-text-secondary)]",
              "after:ml-auto after:font-mono after:text-[11px] after:opacity-60 after:content-[attr(data-shortcut)] hover:after:opacity-90 focus:after:opacity-90"
            )}
            onClick={(event) => { if (!item.disabled) item.action(event.currentTarget); }}
          >
            <span className="truncate">{item.label}</span>
          </button>
        </div>
      ))}
    </div>
  );

  // Pane workspaces establish fixed-position containing blocks and clipping
  // boundaries. Keep viewport-positioned context menus outside those panes.
  return typeof document === "undefined" ? menu : createPortal(menu, document.body);
}

export function LibraryContextMenu({
  context,
  t,
  closing = false,
  onClose,
  onPreview,
  onReveal,
  onRename,
  onMove,
  transferItems = [],
  onOpenContent,
  onViewOperations,
  onViewSuggestions,
  onClearSelection
}: {
  context: LibraryContextMenuState;
  t: Translator;
  closing?: boolean;
  onClose: (reason?: "escape") => void;
  onPreview: (trigger: HTMLElement | null) => void;
  onReveal: () => void;
  onRename?: () => void;
  onMove?: () => void;
  transferItems?: FileLibraryContextMenuItem[];
  onOpenContent: () => void;
  onViewOperations: () => void;
  onViewSuggestions: () => void;
  onClearSelection: () => void;
}) {
  const items: Array<{ label: string; action: (trigger: HTMLElement | null) => void }> = [
    ...transferItems,
    { label: t("libraryPreview"), action: onPreview },
    ...(onMove ? [{ label: t("libraryManualMove"), action: () => onMove() }] : []),
    ...(onRename ? [{ label: t("libraryManualRename"), action: () => onRename() }] : []),
    { label: libraryRevealLabel(t), action: () => { onReveal(); onClose(); } },
    { label: t("contentOpen"), action: () => onOpenContent() },
    { label: t("libraryReviewOperations"), action: () => { onViewOperations(); onClose(); } },
    { label: t("libraryViewSuggestions"), action: () => { onViewSuggestions(); onClose(); } },
    { label: t("libraryClearSelection"), action: () => { onClearSelection(); onClose(); } }
  ];

  return (
    <FileLibraryContextMenu
      x={context.x}
      y={context.y}
      title={context.file.name}
      ariaLabel={t("libraryContextMenu")}
      items={items}
      closing={closing}
      onClose={onClose}
    />
  );
}
