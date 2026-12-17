// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { defaults, useAppearance } from "../src/appearance/preferences";
import { InspectorArtwork } from "../src/views/fileLibrary/context/InspectorArtwork";
import { adaptBrowseEntry } from "../src/views/fileLibrary/presentation/adapters";
import type { MaterializationState } from "../src/types/fileWorkspace";

const workspace = vi.hoisted(() => ({
  requestThumbnail: vi.fn(),
  cancelThumbnail: vi.fn(async () => true)
}));
vi.mock("../src/views/fileLibrary/FileLibraryExperienceProvider", () => ({
  useOptionalFileLibraryExperience: () => ({ controller: { workspace } })
}));

let root: Root;
let host: HTMLElement;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  host = document.createElement("div");
  root = createRoot(host);
  useAppearance.setState({ value: defaults });
  workspace.requestThumbnail.mockResolvedValue(null);
});

afterEach(() => {
  act(() => root.unmount());
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

async function select(id: string, extension = "png", available = true, materialization: MaterializationState = "local") {
  const entry = adaptBrowseEntry({
    ref: { kind: "ephemeral", browseSessionId: "session", entryId: id },
    name: id + "." + extension, displayPath: id + "." + extension, extension, kind: "file", materialization
  });
  await act(async () => root.render(<InspectorArtwork t={makeTranslator("en")} entry={entry} available={available} fallback="classic" />));
}

it("does not request thumbnails for offline, placeholder, audio or classic selections", async () => {
  await select("offline", "jpg", false);
  await select("cloud", "png", true, "remote_placeholder");
  await select("music", "wav");
  expect(host.querySelector(".ap-audio-cover")).not.toBeNull();
  act(() => useAppearance.setState({ value: { ...defaults, style: "classic" } }));
  await select("classic");
  expect(host.textContent).toBe("classic");
  expect(workspace.requestThumbnail).not.toHaveBeenCalled();
});

it("cancels a replaced thumbnail and ignores its late result", async () => {
  let finish!: (value: unknown) => void;
  workspace.requestThumbnail.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  await select("first");
  expect(workspace.requestThumbnail).not.toHaveBeenCalled();
  await act(async () => host.querySelector("button")!.click());
  const request = workspace.requestThumbnail.mock.calls[0][0];
  expect(request.source.entryId).toBe("first");
  expect(request.sessionId).toBe("session");
  await select("next");
  expect(workspace.cancelThumbnail).toHaveBeenCalledWith(request.requestId);
  await act(async () => finish({ bytes: new Uint8Array([1]) }));
  expect(workspace.requestThumbnail).toHaveBeenCalledTimes(1);
  expect(host.querySelector("img")).toBeNull();
  expect(host.querySelector("svg")).not.toBeNull();
});
