// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import SmartFolders from "../src/components/spotlight/SmartFolders";
import { libraryApi } from "../src/api/libraryApi";
import { makeTranslator } from "../src/i18n";
import type { SmartFolder } from "../src/types/domain";

const current = { text: "report*", filters: {
  name: "report", mode: "wildcard" as const, path: "Documents", extension: "pdf",
  kind: "file" as const, sourceId: "only-this-source", minSize: 500, modifiedFrom: 1730000000
} };
const saved: SmartFolder = {
  id: "v1", displayName: "Reports", position: 1, query: { globalSearch: current },
  revision: 2, createdAt: 1, updatedAt: 2, invalidReferences: [], queryFingerprint: "f"
};

describe("main window Smart folders", () => {
  const container = document.createElement("div");
  let root: ReturnType<typeof createRoot>;
  const open = vi.fn();
  const t = makeTranslator("en");
  const find = (title: string) => container.querySelector<HTMLButtonElement>(`button[title="${title}"]`)!;
  const submit = async () => act(async () => { container.querySelector<HTMLButtonElement>('button[type="submit"]')!.click(); });
  const render = async (expanded = true) => act(async () => {
    root.render(<SmartFolders t={t} expanded={expanded} current={current} disabled={false} open={open} />);
  });

  beforeEach(() => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    document.body.append(container);
    root = createRoot(container);
    open.mockReset();
  });
  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    vi.restoreAllMocks();
  });

  it("saves the definition only and keeps source filters on pinned reopen", async () => {
    vi.spyOn(libraryApi, "listSmartFolders").mockResolvedValue([]);
    const create = vi.spyOn(libraryApi, "createSmartFolder").mockResolvedValue(saved);
    const update = vi.spyOn(libraryApi, "updateSmartFolder").mockResolvedValue({ ...saved, position: 0, revision: 3 });
    await render();
    const input = container.querySelector("input")!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "Reports");
      input.dispatchEvent(new InputEvent("input", { bubbles: true }));
    });
    await submit();
    expect(create).toHaveBeenCalledWith({ displayName: "Reports", position: 1, query: { globalSearch: current } });
    await act(async () => find("Pin").click());
    expect(update).toHaveBeenCalledWith({
      displayName: "Reports", position: 0, query: saved.query, id: "v1", expectedRevision: 2
    });
    await render(false);
    act(() => container.querySelector("button")!.click());
    expect(open).toHaveBeenCalledWith(current);
  });

  it.each([7, 30] as const)("recomputes the last %i days on each open", async days => {
    vi.spyOn(libraryApi, "listSmartFolders").mockResolvedValue([saved]);
    const update = vi.spyOn(libraryApi, "updateSmartFolder").mockImplementation(async request => ({ ...saved, ...request }));
    await render();
    const select = container.querySelector("select")!;
    act(() => {
      select.value = String(days);
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    act(() => find("Update query").click());
    await submit();
    const definition = update.mock.calls[0][0].query.globalSearch;
    expect(definition.modifiedWithinDays).toBe(days);
    expect(definition.filters).not.toHaveProperty("modifiedFrom");
    expect(definition.filters).not.toHaveProperty("modifiedTo");
    const clock = vi.spyOn(Date, "now");
    for (const now of [1800000000, 1800086400]) {
      clock.mockReturnValue(now * 1000);
      act(() => find("Reports").click());
      expect(open).toHaveBeenLastCalledWith({ text: current.text, filters: {
        ...current.filters, modifiedFrom: now - days * 86400, modifiedTo: now
      } });
    }
  });

  it("drops an unfinished confirmation when the panel closes", async () => {
    vi.spyOn(libraryApi, "listSmartFolders").mockResolvedValue([saved]);
    await render();
    act(() => find("Delete").click());
    expect(document.activeElement?.textContent).toBe(t("cancel"));
    await render(false);
    await render();
    expect(find("Reports").disabled).toBe(false);
    expect(container.querySelector("input")).toBeTruthy();
  });

  it("requires confirmation to replace or remove a definition and preserves a stale view on failure", async () => {
    vi.spyOn(libraryApi, "listSmartFolders").mockResolvedValue([saved]);
    const update = vi.spyOn(libraryApi, "updateSmartFolder").mockResolvedValue({ ...saved, revision: 3 });
    const remove = vi.spyOn(libraryApi, "deleteLibrarySavedView").mockRejectedValue(new Error("library_saved_view_stale_or_missing"));
    await render();
    act(() => find("Update query").click());
    expect(update).not.toHaveBeenCalled();
    await submit();
    expect(update).toHaveBeenCalledWith(expect.objectContaining({ id: "v1", expectedRevision: 2 }));
    act(() => find("Delete").click());
    expect(remove).not.toHaveBeenCalled();
    await submit();
    expect(remove).toHaveBeenCalledWith({ id: "v1", expectedRevision: 3 });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(t("smartFailed"));
    expect(find("Reports")).toBeTruthy();
  });
});
