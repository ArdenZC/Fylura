import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  DEFAULT_SEARCH_HOTKEY, shortcutConflict, matchesFileShortcut, FILE_SHORTCUTS, isMovePaste, fileShortcutLabel,
  acceleratorFromKeyboardEvent,
  formatHotkeyLabel,
  isValidSearchHotkey,
  matchesAcceleratorEvent
} from "../src/utils/hotkeys";
import { DEFAULT_APP_SETTINGS } from "../src/hooks/useAppSettings";

function keyEvent(init: Partial<KeyboardEvent>): KeyboardEvent {
  return {
    key: "",
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    preventDefault: () => {},
    ...init
  } as KeyboardEvent;
}

describe("search hotkeys", () => {
  it("defaults to a single CmdOrCtrl K accelerator", () => {
    expect(DEFAULT_SEARCH_HOTKEY).toBe("CmdOrCtrl+K");
    expect(DEFAULT_APP_SETTINGS.searchHotkey).toBe("CmdOrCtrl+K");
  });

  it("formats CmdOrCtrl labels by platform", () => {
    expect(formatHotkeyLabel("CmdOrCtrl+K", "darwin")).toBe("⌘ K");
    expect(formatHotkeyLabel("CmdOrCtrl+K", "win32")).toBe("Ctrl K");
    expect(formatHotkeyLabel("CmdOrCtrl+K", "linux")).toBe("Ctrl K");
    expect(formatHotkeyLabel("Ctrl+Shift+K", "win32")).toBe("Ctrl Shift K");
    expect(formatHotkeyLabel("Alt+Space", "win32")).toBe("Alt Space");
  });

  it("matches the configured accelerator from KeyboardEvent modifiers", () => {
    expect(matchesAcceleratorEvent(keyEvent({ key: "k", ctrlKey: true }), "CmdOrCtrl+K", "win32")).toBe(true);
    expect(matchesAcceleratorEvent(keyEvent({ key: "k", metaKey: true }), "CmdOrCtrl+K", "darwin")).toBe(true);
    expect(matchesAcceleratorEvent(keyEvent({ key: "k", shiftKey: true }), "CmdOrCtrl+K", "win32")).toBe(false);
    expect(matchesAcceleratorEvent(keyEvent({ key: " ", altKey: true }), "Alt+Space", "win32")).toBe(true);
  });

  it("rejects invalid recorded hotkeys", () => {
    expect(isValidSearchHotkey("K")).toBe(false);
    expect(isValidSearchHotkey("Enter")).toBe(false);
    expect(isValidSearchHotkey("Ctrl+Enter")).toBe(false);
    expect(isValidSearchHotkey("CmdOrCtrl+K")).toBe(true);
    expect(isValidSearchHotkey("Alt+Space")).toBe(true);
  });

  it("records valid accelerators from keyboard events", () => {
    expect(acceleratorFromKeyboardEvent(keyEvent({ key: "k", ctrlKey: true }), "win32")).toBe("CmdOrCtrl+K");
    expect(acceleratorFromKeyboardEvent(keyEvent({ key: "k", metaKey: true }), "darwin")).toBe("CmdOrCtrl+K");
    expect(acceleratorFromKeyboardEvent(keyEvent({ key: "Escape" }), "win32")).toBeNull();
    expect(acceleratorFromKeyboardEvent(keyEvent({ key: "k" }), "win32")).toBeNull();
  });

  it("registers a new global hotkey before saving it to settings", () => {
    const runtimeProvidersSource = readFileSync(
      resolve("src/hooks/useRuntimeSettings.ts"),
      "utf8"
    );
    const setSearchHotkey = runtimeProvidersSource.slice(
      runtimeProvidersSource.indexOf("const setSearchHotkey = useCallback"),
      runtimeProvidersSource.indexOf("const setSearchScopeMode = useCallback")
    );

    expect(setSearchHotkey).toContain("tauriApi.registerGlobalSearchHotkey(next)");
    expect(setSearchHotkey).toContain("updateSettingsWithResult({ searchHotkey: next }, { register, restore })");
    const save = readFileSync(resolve("src/hooks/useAppSettings.ts"), "utf8").split("const saveIntent = async () => {")[1]!;
    expect(save.indexOf("await hotkey.register()")).toBeGreaterThan(0);
    expect(save.indexOf("await saveSettingsIntent(")).toBeGreaterThan(save.indexOf("await hotkey.register()"));
    expect(save.indexOf("await hotkey.restore(")).toBeGreaterThan(save.indexOf("await saveSettingsIntent("));
    expect(setSearchHotkey).toContain("!status.registered");
    expect(setSearchHotkey).toContain("status.effectiveAccelerator !== next");
    expect(setSearchHotkey).toContain("|| status.error");
    expect(setSearchHotkey).toContain("return false");
    expect(setSearchHotkey).toContain("registerGlobalSearchHotkey(previous)");
    expect(setSearchHotkey).toContain("return saved.persisted && saved.settings.searchHotkey === next");
  });
});

describe("Files shortcuts", () => {
  it("checks platform aliases and both directions of global conflicts", () => {
    const settings = { searchHotkey: "Command+K", newTabShortcut: "CmdOrCtrl+Shift+G" };
    expect(shortcutConflict("folderFilterShortcut", "CmdOrCtrl+K", settings, "darwin")).toBe("searchHotkey");
    expect(shortcutConflict("searchHotkey", "Shift+Ctrl+G", settings, "win32")).toBe("newTabShortcut");
    expect(shortcutConflict("folderFilterShortcut", "CmdOrCtrl+W", settings, "win32")).toBe("closeTabShortcut");
    expect(shortcutConflict("closeTabShortcut", "CmdOrCtrl+Shift+G", DEFAULT_APP_SETTINGS, "darwin")).toBeNull();
  });

  it.each(["Alt+F4", "Shift+K", "CmdOrCtrl+L", "CmdOrCtrl+V", "CmdOrCtrl+Shift+N", "CmdOrCtrl+Delete"])(
    "keeps %s unavailable", next => {
      expect(shortcutConflict("newTabShortcut", next, DEFAULT_APP_SETTINGS, "win32")).toBe("reserved");
    }
  );
});

describe("Files action registry", () => {
  it.each(Object.keys(FILE_SHORTCUTS) as (keyof typeof FILE_SHORTCUTS)[])("resolves %s only for a valid, unique chord", action => {
    const event = keyEvent({ key: "u", ctrlKey: true, shiftKey: true });
    const settings = { ...DEFAULT_APP_SETTINGS, [action]: "CmdOrCtrl+Shift+U" };
    expect(matchesFileShortcut(event, action, settings, "win32")).toBe(true);
    expect(matchesFileShortcut(event, action, { ...settings, searchHotkey: "Control+Shift+U" }, "win32")).toBe(false);
    for (const block of [{ repeat: true }, { isComposing: true }, { keyCode: 229 }, { defaultPrevented: true }]) {
      expect(matchesFileShortcut(keyEvent({ ...event, ...block }), action, settings, "win32")).toBe(false);
    }
    expect(matchesFileShortcut(event, action, { ...settings, [action]: FILE_SHORTCUTS[action] }, "win32")).toBe(false);
  });
});

describe("platform file shortcuts", () => {
  it("shows Finder and Explorer history keys in settings", () => {
    expect(fileShortcutLabel("backShortcut", "darwin")).toBe("⌘ [");
    expect(fileShortcutLabel("forwardShortcut", "darwin")).toBe("⌘ ]");
    expect(fileShortcutLabel("backShortcut", "win32")).toBe("Alt ←");
    expect(fileShortcutLabel("forwardShortcut", "win32")).toBe("Alt →");
  });

  it("recognizes only an exact Mac move-paste including the Option character", () => {
    const move = { metaKey: true, altKey: true, key: "√", code: "KeyV" };
    expect(isMovePaste(keyEvent(move), "darwin")).toBe(true);
    expect(isMovePaste(keyEvent({ ...move, key: "v" }), "darwin")).toBe(true);
    expect(isMovePaste(keyEvent(move), "win32")).toBe(false);
    for (const block of [{ code: "KeyB" }, { ctrlKey: true }, { shiftKey: true }, { repeat: true },
      { altKey: false }, { isComposing: true }, { keyCode: 229 }, { defaultPrevented: true }]) {
      expect(isMovePaste(keyEvent({ ...move, ...block }), "darwin")).toBe(false);
    }
  });
});

describe("built-in clipboard keys", () => {
  it.each([["copyShortcut", "c"], ["cutShortcut", "x"], ["pasteShortcut", "v"]] as const)(
    "keeps %s available with an empty or extra binding", (action, key) => {
      const settings = { ...DEFAULT_APP_SETTINGS, [action]: "" };
      expect(matchesFileShortcut(keyEvent({ key, ctrlKey: true }), action, settings, "win32")).toBe(true);
      expect(matchesFileShortcut(keyEvent({ key, metaKey: true }), action, { ...settings, [action]: "CmdOrCtrl+Shift+U" }, "darwin")).toBe(true);
      expect(matchesFileShortcut(keyEvent({ key, ctrlKey: true, isComposing: true }), action, settings, "win32")).toBe(false);
    }
  );
});
