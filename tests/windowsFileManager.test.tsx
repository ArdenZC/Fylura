// @vitest-environment happy-dom

import { act, StrictMode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { tauriApi } from "../src/api/tauriApi";
import { makeTranslator } from "../src/i18n";
import { useAppStore } from "../src/store/useAppStore";
import { useWindowsFolderHandoff, useWindowsFolderTarget } from "../src/hooks/useWindowsFolderHandoff";
import { WindowsFileManagerSetting } from "../src/views/settings/sections/WindowsFileManagerSetting";

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    getWindowsFileManagerStatus: vi.fn(),
    setWindowsFileManager: vi.fn(),
    takeWindowsFolderRequest: vi.fn(),
    onWindowsFolderAvailable: vi.fn(),
  }
}));

const api = vi.mocked(tauriApi);
const t = makeTranslator("zh");
let root: Root;
let host: HTMLDivElement;
let notify: () => void;
const remove = vi.fn();
const owner = { resume: vi.fn(async () => true), openBrowse: vi.fn() };

function Bridge({ ready, active = true }: { ready: boolean; active?: boolean }) {
  useWindowsFolderHandoff(active, "unavailable");
  useWindowsFolderTarget(owner, ready, "unavailable");
  return null;
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.clearAllMocks();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  useAppStore.setState({ view: "settings", toast: null });
  api.onWindowsFolderAvailable.mockImplementation(async fn => {
    notify = () => fn(null, { event: "windows-folder-available", id: 1, payload: null });
    return remove;
  });
  api.takeWindowsFolderRequest.mockResolvedValue(null);
  owner.openBrowse.mockResolvedValue({ sessionId: "test" });
});
afterEach(async () => {
  document.documentElement.classList.remove("zc-modal-depth");
  await act(async () => { root.unmount(); });
  host.remove();
});

describe("Windows folder integration", () => {
  it("never enables on mount or a focus refresh, offers a one-click reversal and blocks repeated clicks", async () => {
    api.getWindowsFileManagerStatus.mockResolvedValue("disabled");
    api.setWindowsFileManager.mockResolvedValueOnce("enabled").mockResolvedValueOnce("disabled");
    await act(async () => root.render(<StrictMode><WindowsFileManagerSetting t={t} /></StrictMode>));
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(api.setWindowsFileManager).not.toHaveBeenCalled();
    expect(host.textContent).toContain("Win+E");
    const button = () => host.querySelector("button")!;
    expect(button().textContent).toBe("设为默认");
    await act(async () => { button().click(); button().click(); });
    expect(api.setWindowsFileManager.mock.calls).toEqual([[true]]);
    expect(button().textContent).toBe("恢复资源管理器");
    await act(async () => button().click());
    expect(api.setWindowsFileManager.mock.calls).toEqual([[true], [false]]);
    expect(button().textContent).toBe("设为默认");
  });

  it("conflicts and read failures only allow a recheck, partial ownership can only be removed", async () => {
    api.getWindowsFileManagerStatus.mockResolvedValueOnce("conflict").mockRejectedValueOnce(new Error("private"))
      .mockResolvedValueOnce("partial");
    api.setWindowsFileManager.mockResolvedValueOnce("conflict");
    await act(async () => root.render(<WindowsFileManagerSetting t={t} />));
    expect(host.textContent).toContain("已保留原设置");
    const click = () => act(async () => host.querySelector("button")!.click());
    await click();
    expect(host.textContent).toContain("未能确认");
    expect(host.textContent).not.toContain("private");
    await click();
    expect(api.setWindowsFileManager).not.toHaveBeenCalled();
    expect(host.textContent).toContain("移除剩余设置");
    await click();
    expect(api.setWindowsFileManager.mock.calls).toEqual([[false]]);
  });

  it("subscribes before cold start, waits for the active pane and handles a warm drive request", async () => {
    const path = "D:\\路径 & 设计\\项目";
    api.takeWindowsFolderRequest.mockResolvedValueOnce({ path });
    await act(async () => root.render(<StrictMode><Bridge ready={false} /></StrictMode>));
    expect(api.onWindowsFolderAvailable.mock.invocationCallOrder[0]).toBeLessThan(api.takeWindowsFolderRequest.mock.invocationCallOrder[0]!);
    expect(useAppStore.getState().view).toBe("library");
    expect(owner.openBrowse).not.toHaveBeenCalled();
    await act(async () => root.render(<StrictMode><Bridge ready /></StrictMode>));
    expect(owner.openBrowse).toHaveBeenCalledTimes(1);
    expect(owner.openBrowse).toHaveBeenCalledWith({ platform: "windows", routingHint: path, displayHint: path }, expect.any(Function));
    api.takeWindowsFolderRequest.mockResolvedValueOnce({ path: "E:\\" });
    await act(async () => notify());
    expect(owner.openBrowse).toHaveBeenLastCalledWith(expect.objectContaining({ routingHint: "E:\\" }), expect.any(Function));
    expect(owner.openBrowse).toHaveBeenCalledTimes(2);
    await act(async () => root.render(null));
    expect(remove).toHaveBeenCalledTimes(api.onWindowsFolderAvailable.mock.calls.length);
  });

  it("drains a burst in order after restore even when notifications were coalesced", async () => {
    api.takeWindowsFolderRequest
      .mockResolvedValueOnce({ path: "D:\\first" })
      .mockResolvedValueOnce({ path: null })
      .mockResolvedValueOnce({ path: "E:\\second" });
    await act(async () => root.render(<Bridge ready={false} />));
    await act(async () => { notify(); notify(); });
    expect(api.takeWindowsFolderRequest).toHaveBeenCalledTimes(1);
    expect(owner.openBrowse).not.toHaveBeenCalled();
    await act(async () => root.render(<Bridge ready />));
    expect(owner.openBrowse.mock.calls.map(call => call[0].routingHint)).toEqual(["D:\\first", "E:\\second"]);
    expect(api.takeWindowsFolderRequest).toHaveBeenCalledTimes(4);
  });

  it("leaves search alone, respects a modal and brings the workspace forward for Win+E", async () => {
    await act(async () => root.render(<Bridge ready active={false} />));
    expect(api.onWindowsFolderAvailable).not.toHaveBeenCalled();
    document.documentElement.classList.add("zc-modal-depth");
    api.takeWindowsFolderRequest.mockResolvedValueOnce({ path: null });
    await act(async () => root.render(<Bridge ready />));
    expect(useAppStore.getState().view).toBe("settings");
    expect(api.takeWindowsFolderRequest).not.toHaveBeenCalled();
    await act(async () => {
      document.documentElement.classList.remove("zc-modal-depth");
      await new Promise(resolve => setTimeout(resolve, 10));
    });
    expect(useAppStore.getState().view).toBe("library");
    expect(owner.openBrowse).not.toHaveBeenCalled();
  });

  it("discards navigation abandoned during restore and reports a rejected path without exposing it", async () => {
    api.takeWindowsFolderRequest.mockResolvedValueOnce({ path: "D:\\old" });
    await act(async () => root.render(<Bridge ready={false} />));
    await act(async () => { useAppStore.getState().setView("settings"); useAppStore.getState().setView("library"); });
    await act(async () => root.render(<Bridge ready />));
    expect(owner.openBrowse).not.toHaveBeenCalled();
    api.takeWindowsFolderRequest.mockResolvedValueOnce({ path: "D:\\private" });
    owner.openBrowse.mockRejectedValueOnce(new Error("private"));
    await act(async () => notify());
    expect(useAppStore.getState().toast).toMatchObject({ message: "unavailable", type: "error" });
    expect(owner.openBrowse).toHaveBeenCalledTimes(1);
  });
});
