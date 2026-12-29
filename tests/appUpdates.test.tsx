// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppUpdates } from "../src/components/AppUpdates";
import { UpdateSettings } from "../src/views/settings/sections/AboutSettingsSection";
import { makeTranslator } from "../src/i18n";

const api = vi.hoisted(() => ({ checkAppUpdate: vi.fn(), installAppUpdate: vi.fn() }));
vi.mock("../src/api/tauriApi", () => ({ tauriApi: api }));
const t = makeTranslator("zh");
const save = vi.fn();
const notify = vi.fn();
let root: Root;
let host: HTMLDivElement;
function render(enabled: boolean, ready = true) {
  return act(async () => root.render(
    <AppUpdates enabled={enabled} ready={ready} save={save} chinese notify={notify} t={t}>
      <UpdateSettings t={t} />
    </AppUpdates>
  ));
}
async function click(label: string) {
  const button = Array.from(host.querySelectorAll("button")).find(node => node.textContent === label);
  expect(button).toBeDefined();
  await act(async () => button!.click());
}
beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.useFakeTimers();
  vi.resetAllMocks();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("application updates", () => {
  it("only checks in an opted-in main window and stops on opt-out", async () => {
    api.checkAppUpdate.mockResolvedValue({ latest: "1.5.0", available: true, installable: true });
    await render(true, false);
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    await render(false);
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(api.checkAppUpdate).not.toHaveBeenCalled();
    await act(async () => host.querySelector<HTMLElement>('[role="switch"]')!.click());
    expect(save).toHaveBeenCalledWith(true);
    await render(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(api.checkAppUpdate).toHaveBeenCalledTimes(1);
    expect(notify).toHaveBeenCalledWith(expect.stringContaining("1.5.0"));
    await render(false);
    await act(async () => { await vi.advanceTimersByTimeAsync(86_410_000); });
    expect(api.checkAppUpdate).toHaveBeenCalledTimes(1);
    expect(api.installAppUpdate).not.toHaveBeenCalled();
  });
  it("offers manual checks without a signing key, distinguishes missing releases and offline failures", async () => {
    api.checkAppUpdate.mockResolvedValueOnce({ latest: null, available: false, installable: false })
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce({ latest: "1.1.0", available: true, installable: false });
    await render(false);
    await click(t("appUpdateCheck"));
    expect(host.textContent).toContain(t("appUpdateUnpublished"));
    await click(t("appUpdateCheck"));
    expect(host.textContent).toContain(t("appUpdateCheckFailed"));
    await click(t("appUpdateCheck"));
    expect(host.textContent).toContain("1.1.0");
    expect(host.textContent).not.toContain(t("appUpdateInstall"));
    expect(api.installAppUpdate).not.toHaveBeenCalled();
  });
  it("requests native confirmation only for the chosen version and preserves it when canceled", async () => {
    api.checkAppUpdate.mockResolvedValue({ latest: "1.3.0", available: true, installable: true });
    api.installAppUpdate.mockResolvedValue(false);
    await render(false);
    await click(t("appUpdateCheck"));
    expect(api.installAppUpdate).not.toHaveBeenCalled();
    await click(t("appUpdateInstall"));
    expect(api.installAppUpdate).toHaveBeenCalledWith("1.3.0", true);
    expect(host.textContent).toContain("1.3.0");
    expect(host.textContent).not.toContain(t("appUpdateInstallFailed"));
  });
});
