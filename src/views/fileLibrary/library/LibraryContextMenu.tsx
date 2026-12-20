import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { playOverlayEnter, playOverlayExit } from "../../../utils/motion";
import type { FileLibrarySummary } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { cn } from "../../../utils/tw";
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
  ariaKeyShortcuts?: string;
  dividerBefore?: boolean;
  danger?: boolean;
}

export type FileLibraryMenuShortcutAction =
  | "copy"
  | "cut"
  | "paste"
  | "rename"
  | "safe_delete"
  | "new_folder"
  | "refresh";

export function fileLibraryMenuShortcut(
  action: FileLibraryMenuShortcutAction,
  platform: NodeJS.Platform | "browser" = "browser"
): string {
  const isMac = platform === "darwin";
  switch (action) {
    case "copy":
      return isMac ? "⌘C" : "Ctrl+C";
    case "cut":
      return isMac ? "⌘X" : "Ctrl+X";
    case "paste":
      return isMac ? "⌘V" : "Ctrl+V";
    case "rename":
      return "F2";
    case "safe_delete":
      return isMac ? "⌘⌫" : "Del";
    case "new_folder":
      return isMac ? "⇧⌘N" : "Ctrl+Shift+N";
    case "refresh":
      return isMac ? "⌘R" : "F5";
  }
}

export function fileLibraryMenuAriaKeyShortcuts(
  action: FileLibraryMenuShortcutAction,
  platform: NodeJS.Platform | "browser" = "browser"
): string {
  const isMac = platform === "darwin";
  switch (action) {
    case "copy":
      return isMac ? "Meta+C" : "Control+C";
    case "cut":
      return isMac ? "Meta+X" : "Control+X";
    case "paste":
      return isMac ? "Meta+V" : "Control+V";
    case "rename":
      return "F2";
    case "safe_delete":
      return isMac ? "Meta+Backspace" : "Delete";
    case "new_folder":
      return isMac ? "Shift+Meta+N" : "Control+Shift+N";
    case "refresh":
      return isMac ? "Meta+R" : "F5";
  }
}

export function libraryTransferMenuItems({
  t,
  platform = "browser",
  closeContextMenu,
  requestAction,
}: {
  t: Translator;
  platform?: NodeJS.Platform | "browser";
  closeContextMenu: (reason?: "action" | "dialog-handoff") => void;
  requestAction: (action: "copy" | "cut" | "paste" | "basket") => void;
}): FileLibraryContextMenuItem[] {
  return (["copy", "cut", "paste", "basket"] as const).map((action) => {
    const hasShortcut = action !== "basket";
    return {
      label: t(action === "basket" ? "fmAddBasket" : action === "copy" ? "fmCopy" : action === "cut" ? "fmCut" : "fmPaste"),
      shortcut: hasShortcut ? fileLibraryMenuShortcut(action, platform) : undefined,
      ariaKeyShortcuts: hasShortcut ? fileLibraryMenuAriaKeyShortcuts(action, platform) : undefined,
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
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const menuRef = useRef<HTMLDivElement | null>(null);

  useLayoutEffect(() => {
    const menu = menuRef.current;
    if (!menu) return;
    const position = () => {
      // Measure the untransformed box, including during the entrance animation.
      const left = Math.max(8, Math.min(x, window.innerWidth - menu.offsetWidth - 8));
      const top = Math.max(8, Math.min(y, window.innerHeight - menu.offsetHeight - 8));
      menu.style.left = `${left}px`;
      menu.style.top = `${top}px`;
      const active = document.activeElement;
      if (active instanceof HTMLElement && menu.contains(active)) {
        active.scrollIntoView?.({ block: "nearest", inline: "nearest" });
      }
    };
    position();
    window.addEventListener("resize", position);
    itemRefs.current.find((item) => item && !item.disabled)?.focus();
    const above = y > window.innerHeight / 2;
    const originX = x > window.innerWidth / 2 ? "right" : "left";
    playOverlayEnter(menu, "menu", { above, origin: `${originX} ${above ? "bottom" : "top"}` });
    return () => window.removeEventListener("resize", position);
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
      style={{ left: x, top: y, width: "max-content", minWidth: "min(240px, 100vw - 16px)", maxHeight: "calc(100vh - 16px)", maxWidth: "min(340px, 100vw - 16px)" }}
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
            <div role="separator" className="my-0.5 h-px bg-[var(--zc-divider)]" />
          ) : null}
          <button
            ref={(element) => {
              itemRefs.current[index] = element;
            }}
            type="button"
            role="menuitem"
            aria-label={item.label}
            aria-keyshortcuts={item.ariaKeyShortcuts ?? item.shortcut}
            disabled={item.disabled}
            title={item.title}
            data-shortcut={item.shortcut}
            data-danger={item.danger ? "true" : undefined}
            className={cn(
              "zc-context-menuitem group flex h-[27px] min-h-[27px] items-center justify-between gap-4 rounded-[6px] px-2.5 text-left text-[12.5px] font-normal",
              item.danger ? "text-[var(--zc-danger-text)]" : "text-[var(--zc-text-primary)]",
              "min-w-0",
              "focus:bg-[var(--zc-primary)] focus:text-white focus:outline-none",
              "disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-[var(--zc-text-secondary)]"
            )}
            onPointerMove={(event) => {
              if (event.pointerType !== "touch" && !item.disabled && document.activeElement !== event.currentTarget) {
                event.currentTarget.focus({ preventScroll: true });
              }
            }}
            onClick={(event) => { if (!item.disabled) item.action(event.currentTarget); }}
          >
            <span className="truncate">{item.label}</span>
            {item.shortcut ? (
              <kbd aria-hidden="true" className="ml-auto shrink-0 pl-3 font-mono text-[11px] opacity-65 group-hover:opacity-95 group-focus:opacity-95">
                {item.shortcut}
              </kbd>
            ) : null}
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
  const items: FileLibraryContextMenuItem[] = [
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
