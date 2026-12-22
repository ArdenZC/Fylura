import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { observeMainWindowFrame, performCloseBehavior, performWindowAction } from "../src/hooks/useWindowBehavior";

const tauriWindowMock = vi.hoisted(() => {
  const currentWindow = {
    hide: vi.fn(async () => undefined),
    minimize: vi.fn(async () => undefined),
    maximize: vi.fn(async () => undefined),
    unmaximize: vi.fn(async () => undefined),
    isMaximized: vi.fn(async () => false),
    isFullscreen: vi.fn(async () => false),
    close: vi.fn(async () => undefined)
  };
  return {
    currentWindow,
    getCurrentWindow: vi.fn(() => currentWindow)
  };
});

const tauriCoreMock = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  invoke: vi.fn(async () => undefined)
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: tauriWindowMock.getCurrentWindow
}));

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: tauriCoreMock.isTauri,
  invoke: tauriCoreMock.invoke
}));

vi.mock("../src/utils/runtimeMode", () => ({
  isBrowserMockEnabled: () => false
}));

describe("close behavior state machine", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    tauriWindowMock.currentWindow.hide.mockResolvedValue(undefined);
    tauriWindowMock.currentWindow.minimize.mockResolvedValue(undefined);
    tauriWindowMock.currentWindow.maximize.mockResolvedValue(undefined);
    tauriWindowMock.currentWindow.unmaximize.mockResolvedValue(undefined);
    tauriWindowMock.currentWindow.isMaximized.mockResolvedValue(false);
    tauriCoreMock.invoke.mockResolvedValue(undefined);
  });

  it("opens the close choice dialog for ask", () => {
    const setIsCloseChoiceOpen = vi.fn();

    performCloseBehavior("ask", setIsCloseChoiceOpen);

    expect(setIsCloseChoiceOpen).toHaveBeenCalledWith(true);
    expect(tauriWindowMock.getCurrentWindow).not.toHaveBeenCalled();
    expect(tauriCoreMock.invoke).not.toHaveBeenCalled();
  });

  it("destroys the main UI runtime for the background close choice", async () => {
    const setIsCloseChoiceOpen = vi.fn();

    performCloseBehavior("minimize", setIsCloseChoiceOpen);
    await Promise.resolve();

    expect(setIsCloseChoiceOpen).toHaveBeenCalledWith(false);
    expect(tauriCoreMock.invoke).toHaveBeenCalledWith("enter_background", { lastView: "scanner" });
    expect(tauriWindowMock.currentWindow.hide).not.toHaveBeenCalled();
    expect(tauriWindowMock.currentWindow.minimize).not.toHaveBeenCalled();
    expect(tauriWindowMock.currentWindow.close).not.toHaveBeenCalled();
  });

  it("invokes the app-level quit command for quit", async () => {
    const setIsCloseChoiceOpen = vi.fn();

    performCloseBehavior("quit", setIsCloseChoiceOpen);
    await Promise.resolve();

    expect(setIsCloseChoiceOpen).toHaveBeenCalledWith(false);
    expect(tauriCoreMock.invoke).toHaveBeenCalledWith("quit_app", undefined);
    expect(tauriWindowMock.getCurrentWindow).not.toHaveBeenCalled();
  });

  it("reports background teardown failures", async () => {
    const setIsCloseChoiceOpen = vi.fn();
    const onError = vi.fn();
    const error = new Error("ACL denied");
    tauriCoreMock.invoke.mockRejectedValueOnce(error);

    performCloseBehavior("minimize", setIsCloseChoiceOpen, onError);
    await Promise.resolve();
    await Promise.resolve();

    expect(onError).toHaveBeenCalledWith(error);
  });

  it("reports window action failures", async () => {
    const requestClose = vi.fn();
    const onError = vi.fn();
    const error = new Error("Command core:window|allow-minimize not allowed by ACL");
    tauriWindowMock.currentWindow.minimize.mockRejectedValueOnce(error);

    await performWindowAction("minimize", requestClose, onError);

    expect(onError).toHaveBeenCalledWith(error);
    expect(requestClose).not.toHaveBeenCalled();
  });
});

describe("native main window corners", () => {
  const root = { toggleAttribute: vi.fn(), removeAttribute: vi.fn() };
  const win = tauriWindowMock.currentWindow;
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers();
    vi.stubGlobal("window", new EventTarget());
    vi.stubGlobal("document", { documentElement: root });
    win.isMaximized.mockResolvedValue(false);
    win.isFullscreen.mockResolvedValue(false);
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("leaves the browser canvas alone", () => {
    tauriCoreMock.isTauri.mockReturnValueOnce(false);
    expect(observeMainWindowFrame()).toBeUndefined();
    expect(tauriWindowMock.getCurrentWindow).not.toHaveBeenCalled();
  });

  it("rounds restored windows only and coalesces native resize bursts", async () => {
    const stop = observeMainWindowFrame();
    await vi.runAllTimersAsync();
    expect(root.toggleAttribute).toHaveBeenCalledWith("data-main-windowed", true);
    for (const [maximized, fullscreen, rounded] of [[true, false, false], [false, true, false], [false, false, true]] as const) {
      win.isMaximized.mockResolvedValue(maximized);
      win.isFullscreen.mockResolvedValue(fullscreen);
      window.dispatchEvent(new Event("resize"));
      window.dispatchEvent(new Event("resize"));
      await vi.runAllTimersAsync();
      expect(root.toggleAttribute).toHaveBeenLastCalledWith("data-main-windowed", rounded);
    }
    expect(win.isMaximized).toHaveBeenCalledTimes(4);
    stop?.();
    expect(root.removeAttribute).toHaveBeenCalledWith("data-main-windowed");
  });

  it("ignores obsolete reads and keeps square edges when native state is unavailable", async () => {
    let resolveFirst!: (maximized: boolean) => void;
    win.isMaximized.mockReturnValueOnce(new Promise<boolean>((resolve) => { resolveFirst = resolve; }));
    const stop = observeMainWindowFrame();
    win.isFullscreen.mockRejectedValueOnce(new Error("unavailable"));
    window.dispatchEvent(new Event("resize"));
    await vi.runAllTimersAsync();
    resolveFirst(false);
    await vi.runAllTimersAsync();
    expect(root.toggleAttribute).toHaveBeenCalledExactlyOnceWith("data-main-windowed", false);
    window.dispatchEvent(new Event("resize"));
    stop?.();
    window.dispatchEvent(new Event("resize"));
    await vi.runAllTimersAsync();
    expect(win.isMaximized).toHaveBeenCalledTimes(2);
  });
});
