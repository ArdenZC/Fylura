// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { usePreviewShortcut } from "../src/views/fileLibrary/preview/usePreviewShortcut";

const context = vi.hoisted(() => ({
  platform: "win32",
  settings: { previewShortcut: "CmdOrCtrl+E", searchHotkey: "CmdOrCtrl+K" }
}));
vi.mock("../src/contexts/AppContexts", () => ({
  useChromeContext: () => context,
  useSettingsContext: () => context
}));
vi.mock("../src/views/fileLibrary/workbench/PaneContext", () => ({ usePane: () => null }));

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

it.each(["win32", "darwin"])("routes the extra %s preview shortcut to the list, excluding menus and editors", platform => {
  context.platform = platform;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const open = vi.fn(() => true);
  function Workspace() {
    usePreviewShortcut(open);
    return <><div role="listbox" tabIndex={0} /><div role="menu"><button>Rename</button></div>
      <div contentEditable="plaintext-only" tabIndex={0} /></>;
  }
  function press(selector: string, init: KeyboardEventInit = {}) {
    const target = host.querySelector<HTMLElement>(selector)!;
    target.focus();
    const event = new KeyboardEvent("keydown", {
      key: "e", ctrlKey: platform === "win32", metaKey: platform === "darwin",
      bubbles: true, cancelable: true, ...init
    });
    target.dispatchEvent(event);
    return event.defaultPrevented;
  }
  try {
    act(() => root.render(<Workspace />));
    expect(press("button")).toBe(false);
    expect(press("[contenteditable]")).toBe(false);
    expect(press("[role=listbox]", { isComposing: true })).toBe(false);
    expect(press("[role=listbox]", { repeat: true })).toBe(false);
    expect(open).not.toHaveBeenCalled();
    expect(press("[role=listbox]")).toBe(true);
    expect(open).toHaveBeenCalledExactlyOnceWith(0, host.querySelector("[role=listbox]"));
  } finally {
    act(() => root.unmount());
    host.remove();
  }
});
