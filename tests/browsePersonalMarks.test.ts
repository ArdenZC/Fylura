// @vitest-environment happy-dom
import { expect, it } from "vitest";
import { mockFileWorkspaceInvoke } from "../src/api/fileWorkspaceMockApi";
import type { BrowseOpenResponse, BrowsePage } from "../src/types/fileWorkspace";
import { makeTranslator } from "../src/i18n";
import { countBrowseMarksByTag, deleteCustomTag, observeTargets, saveCustomTag, updateBrowseMarks } from "../src/views/fileLibrary/context/browsePersonalMarksStore";

it("retains legacy records, edits tags in batches and tracks identity through rename and replacement", () => {
  const t = makeTranslator("en");
  const storage = "fylura:browse-personal-marks-v1";
  const legacy = { starred: true, note: "original", tagIds: ["archive"], updatedAt: 1 };
  localStorage.setItem(storage, JSON.stringify({ "c:/a": legacy }));
  const read = () => JSON.parse(localStorage.getItem(storage)!);
  const tag = saveCustomTag("Research", t)!;
  expect(saveCustomTag(" research ", t)).toBeNull();
  const a = { key: "object:v1:1", displayPath: "C:/a" };
  const b = { key: "object:v1:2", displayPath: "D:/b" };
  updateBrowseMarks([a, b], () => ({ tagIds: [tag.id] }));
  expect(read()[a.key].note).toBe("");
  updateBrowseMarks([a], () => ({ note: "new", starred: true }));
  expect(countBrowseMarksByTag()[tag.id]).toBe(2);
  expect(saveCustomTag("Archive A", t, tag.id)?.id).toBe(tag.id);
  observeTargets([{ ...a, displayPath: "C:/moved" }]);
  expect(read()[a.key]).toMatchObject({ displayPath: "C:/moved", note: "new", starred: true, tagIds: [tag.id] });
  observeTargets([{ key: "object:v1:3", displayPath: "C:/moved" }]);
  expect(read()[a.key].replaced).toBe(true);
  expect(read()["object:v1:3"]).toBeUndefined();
  deleteCustomTag(tag.id);
  expect(read()["c:/a"]).toEqual(legacy);
  expect(read()[a.key]).toMatchObject({ starred: true, note: "new", tagIds: [] });
  expect(read()[b.key]).toBeUndefined();
});

it("keeps a display-only alias on the physical item, never a replacement", () => {
  const target = { key: "object:v1:alias", displayPath: "C:/real.txt" };
  const read = () => JSON.parse(localStorage.getItem("fylura:browse-personal-marks-v1")!);
  updateBrowseMarks([target], () => ({ alias: "  review  " }));
  expect(read()[target.key]).toMatchObject({ alias: "review", displayPath: "C:/real.txt" });
  expect(() => updateBrowseMarks([target], () => ({ alias: "bad\u202eexe" }))).toThrow();
  expect(() => updateBrowseMarks([target], () => ({ alias: "a".repeat(81) }))).toThrow();
  observeTargets([{ ...target, displayPath: "C:/new.txt" }]);
  observeTargets([{ key: "object:v1:new", displayPath: "C:/new.txt" }]);
  expect(read()[target.key]).toMatchObject({ alias: "review", displayPath: "C:/new.txt", replaced: true });
  expect(read()["object:v1:new"]).toBeUndefined();
  updateBrowseMarks([target], () => ({ alias: " " }));
  expect(read()[target.key]).toBeUndefined();
});

it("projects keys only for live opaque Browse refs and caps each request", async () => {
  const opened = await mockFileWorkspaceInvoke<BrowseOpenResponse>("file_workspace_browse_open", { request: { platform: "windows", routingHint: "C:/U1/Source" } });
  const page = await mockFileWorkspaceInvoke<BrowsePage>("file_workspace_browse_start_enumeration", { request: {
    sessionId: opened.sessionId, requestId: "marks", pathRef: opened.rootPathRef, pageSize: 16
  } });
  const keys = (entryRefs: unknown[]) => mockFileWorkspaceInvoke("file_workspace_browse_mark_keys", { request: { entryRefs } });
  const ref = page.entries[0].ref;
  expect(await keys([ref, { ...ref, entryId: "unknown" }])).toEqual([expect.stringMatching(/^mock:/), null]);
  await expect(keys(Array(129).fill(ref))).rejects.toThrow();
  await mockFileWorkspaceInvoke("file_workspace_browse_dispose", { request: { sessionId: opened.sessionId } });
  expect(await keys([ref])).toEqual([null]);
});
