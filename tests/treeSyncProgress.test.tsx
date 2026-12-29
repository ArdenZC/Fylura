// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { fileManagementApi as api, type TreeSyncScan } from "../src/api/fileManagementApi";
import type { BrowseSourceOwner } from "../src/views/fileLibrary/browse/browseSourceOwner";
import { TreeSync } from "../src/views/fileLibrary/compare/TreeSync";

vi.mock("../src/contexts/AppContexts", () => ({ useI18nContext: () => ({ language: "zh" }) }));

const owner = (id: string) => ({ sessionId: id, currentPathRef: { id } }) as BrowseSourceOwner;
const finished: TreeSyncScan = { items: [], visible: [1, 1], hidden: [0, 0], mirrorAllowed: true };
let container: HTMLElement;
let root: Root;
const onBusy = vi.fn();

async function click(text: string) {
  const button = [...container.querySelectorAll("button")].find((b) => b.textContent === text);
  expect(button).toBeDefined();
  await act(async () => button!.click());
}

beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.spyOn(api, "disposeTree").mockResolvedValue(undefined);
  vi.spyOn(api, "scanTree").mockResolvedValue({ cursor: "once", verified: 1, verifiedBytes: 42 });
  container = document.body.appendChild(document.createElement("div"));
  root = createRoot(container);
  await act(async () => root.render(
    <TreeSync sources={[owner("left"), owner("right")]} ready locked={false} onBusy={onBusy} />
  ));
  await click("核验并规划整树同步");
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  onBusy.mockClear();
});

it("keeps planning unavailable until the same scan finishes", async () => {
  const resume = vi.spyOn(api, "resumeTree").mockResolvedValue(finished);
  expect(container.querySelector('[role="status"]')?.textContent).toContain("尚未生成计划");
  expect(container.querySelector(".sync-plan")).toBeNull();
  await click("继续核验");
  expect(resume).toHaveBeenCalledWith(vi.mocked(api.scanTree).mock.calls[0][0], "once");
  expect(container.querySelector(".sync-plan")).not.toBeNull();
  expect(container.textContent).not.toContain("继续核验");
  expect(onBusy).toHaveBeenLastCalledWith(false);
});

it("ignores results returned after cancelling a continuation", async () => {
  let finish!: (value: TreeSyncScan) => void;
  vi.spyOn(api, "resumeTree").mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  await click("继续核验");
  await click("取消整树核验");
  expect(api.disposeTree).toHaveBeenCalledWith(vi.mocked(api.scanTree).mock.calls[0][0]);
  await act(async () => finish(finished));
  expect(container.querySelector(".sync-plan")).toBeNull();
  expect(container.textContent).toContain("核验并规划整树同步");
  expect(onBusy).toHaveBeenLastCalledWith(false);
});
