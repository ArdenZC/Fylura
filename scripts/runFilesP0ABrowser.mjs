/** Files P0-A rendered regression. Browser mock only; never native acceptance. */
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { chromium } from "playwright";
import { createServer } from "vite";

const output = process.env.FILES_P0A_OUTPUT_DIR ?? "/tmp/fylura-files-p0a-browser";
await mkdir(output, { recursive: true });
const server = await createServer({ server: { host: "127.0.0.1", port: 0 } });
await server.listen();
const browser = await chromium.launch({ headless: true });
const errors = [];
try {
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 } });
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32", configurable: true });
    localStorage.setItem("zc-onboarding-complete", "true");
    localStorage.setItem("zc-language", "en");
    localStorage.setItem("zc-theme", "light");
  });
  await page.goto(`${server.resolvedUrls.local[0]}?browser-mock=1&u3-folder-move=1&finder-fixture=1`);
  assert.equal(await page.title(), "Fylura");
  await page.getByRole("button", { name: "Files", exact: true }).click();
  const pane = page.locator("[data-pane-id]").first();
  await pane.getByRole("button", { name: "Edit path (Ctrl/Cmd+L)", exact: true }).click();
  await pane.getByRole("textbox", { name: "Folder path", exact: true }).fill("C:/U3/Left");
  await pane.getByRole("textbox", { name: "Folder path", exact: true }).press("Enter");
  const header = (field) => pane.locator(`[data-browse-sort-column="${field}"]`);
  // The rendered list keeps only the compact detail columns as sortable
  // headers. Creation time is available from the folder sort control, not as
  // a visible list column, so exercise those two current UI paths separately.
  for (const field of ["name", "type", "size", "modified"]) {
    await header(field).click();
    await page.waitForFunction((field) => document.querySelector(`[data-browse-sort-column="${field}"]`)?.getAttribute("aria-pressed") === "true", field);
    assert.match(await header(field).getAttribute("aria-label"), /Ascending/);
    await header(field).press("Enter");
    await page.waitForFunction((field) => document.querySelector(`[data-browse-sort-column="${field}"]`)?.textContent.includes("↓"), field);
    assert.match(await header(field).getAttribute("aria-label"), /Descending/);
  }
  const queryMenu = pane.locator("[data-file-library-query-menu]");
  await queryMenu.locator("summary").click();
  const sort = queryMenu.locator("[data-browse-sort]");
  await sort.selectOption("created");
  await page.waitForFunction(() => document.querySelector("[data-browse-sort]")?.value === "created");
  assert.equal(await sort.inputValue(), "created");
  const direction = pane.getByRole("button", { name: "Sort direction", exact: true });
  await direction.click();
  await page.waitForFunction(() => document.querySelector("[data-browse-sort]")?.value === "created"
    && document.querySelector('button[aria-label="Sort direction"]')?.textContent?.includes("Ascending"));
  await page.getByRole("button", { name: "New tab", exact: true }).click();
  await page.getByRole("tab", { name: "Tab: Left", exact: true }).click();
  assert.equal(await sort.inputValue(), "created");
  await header("name").click();
  const row = pane.locator('[data-browse-entry][data-file-entry-kind="file"]').first();
  await row.waitFor();
  const list = pane.locator('[data-shared-file-list-source="browse"]');
  await row.dblclick();
  await pane.getByText(/Cannot open this file/).first().waitFor();
  // The mock explicitly refuses OS launch. Failure feedback proves activation
  // reaches launch rather than silently doing nothing or opening Quick Preview.
  assert.equal(await page.locator('[data-preview-host]').count(), 0);
  await row.click();
  await list.press("Enter");
  await pane.getByText(/Cannot open this file/).first().waitFor();
  let lightContextMenuBackground = "";
  for (const label of ["Open", "Open with…", "Open file location"]) {
    await row.click({ button: "right" });
    const menu = page.getByRole("menu");
    if (!lightContextMenuBackground) {
      lightContextMenuBackground = await menu.evaluate((element) => getComputedStyle(element).backgroundColor);
      await menu.getByRole("menuitem", { name: "Windows system menu…", exact: true }).waitFor();
    }
    await menu.getByRole("menuitem", { name: label, exact: true }).click();
    await pane.getByText(label === "Open file location" ? /Cannot show this item/ : /Cannot open this file/).first().waitFor();
  }
  await row.click();
  await list.press("Space");
  // Existing Preview surface remains separately keyboard-invoked.
  await page.locator('[data-preview-host]').first().waitFor();
  await page.keyboard.press("Escape");
  await page.screenshot({ path: path.join(output, "desktop.png") });
  await page.setViewportSize({ width: 900, height: 700 });
  await row.click({ button: "right" });
  const menu = page.getByRole("menu");
  // The menu clamps its measured position in a mount effect. Wait for that
  // layout pass before checking the final viewport bounds.
  await page.waitForFunction(() => {
    const element = document.querySelector("[data-context-menu]");
    if (!element) return false;
    const rect = element.getBoundingClientRect();
    return rect.top >= 0 && rect.bottom <= window.innerHeight + 1;
  });
  const bounds = await menu.boundingBox();
  assert.ok(bounds.y >= 0 && bounds.y + bounds.height <= 701, "context menu must fit viewport");
  await menu.evaluate((element) => Promise.all(element.getAnimations().map((animation) => animation.finished.catch(() => undefined))));
  await menu.press("End");
  assert.equal(await menu.getByRole("menuitem").last().evaluate((el) => el === document.activeElement), true);
  await page.screenshot({ path: path.join(output, "narrow-menu.png") });
  await menu.press("Escape");
  assert.equal(await list.evaluate((el) => el === document.activeElement), true);
  const folder = pane.locator('[data-browse-entry][data-file-entry-kind="directory"]').first();
  const check = folder.locator("[data-row-select-toggle]");
  await check.dblclick();
  assert.equal(await folder.getAttribute("aria-selected"), "false", "two checkbox clicks must not open a folder");
  await folder.dragTo(row);
  assert.equal(await folder.isVisible(), true, "releasing a drag must not open the source folder");
  await folder.locator("[data-entry-name]").click();
  assert.equal(await folder.getAttribute("aria-selected"), "true");
  assert.equal(await folder.locator(".shared-file-list-checkbox svg").count(), 0);
  assert.equal(await pane.locator(".shared-file-list-select-all:visible").first().evaluate(el => el.checked || el.indeterminate), false);
  await check.click();
  assert.equal(await folder.getAttribute("aria-selected"), "true");
  assert.equal(await folder.locator(".shared-file-list-checkbox svg").count(), 1);
  await check.click();
  assert.equal(await folder.getAttribute("aria-selected"), "false");
  // Observe the actual checkmark even if navigation unmounts the row immediately.
  const selection = await folder.evaluateHandle(element => {
    const changes = [];
    const observer = new MutationObserver(records => changes.push(...records.filter(r => r.addedNodes.length)));
    observer.observe(element.querySelector(".shared-file-list-checkbox"), { childList: true });
    return { observer, changes };
  });
  await folder.dblclick();
  await pane.locator('[data-file-entry-name="nested"]').waitFor();
  assert.equal(await selection.evaluate(({ observer, changes }) => {
    observer.disconnect();
    return changes.length;
  }), 0, "entering a folder must not flash a checkmark first");
  await selection.dispose();

  // The existing Finder fixture supplies a long file title. Exercise all four
  // viewport corners and short-height scrolling against the rendered menu.
  await pane.getByRole("button", { name: "Edit path (Ctrl/Cmd+L)", exact: true }).click();
  const pathInput = pane.getByRole("textbox", { name: "Folder path", exact: true });
  await pathInput.fill("C:/U3/Finder/Documents/Workspace");
  await pathInput.press("Enter");
  const longName = "非常长的文件名称用于验证 Finder 列视图中的截断与预览布局-2026.pdf";
  const longRow = pane.locator(`[data-file-entry-name="${longName}"]`);
  const finderList = pane.locator('[data-shared-file-list-source="browse"]');
  await finderList.evaluate((element) => { element.scrollTop = element.scrollHeight; });
  await longRow.waitFor();
  assert.deepEqual(errors, []);

  await page.setViewportSize({ width: 900, height: 700 });
  const openAt = async (x, y) => {
    await longRow.evaluate((element, point) => {
      element.dispatchEvent(new MouseEvent("contextmenu", {
        bubbles: true,
        cancelable: true,
        clientX: point.x,
        clientY: point.y
      }));
    }, { x, y });
    const menu = page.getByRole("menu");
    await page.waitForFunction(() => {
      const element = document.querySelector("[data-context-menu]");
      if (!element) return false;
      const rect = element.getBoundingClientRect();
      return rect.left >= 0 && rect.top >= 0
        && rect.right <= window.innerWidth + 1
        && rect.bottom <= window.innerHeight + 1;
    });
    return menu;
  };
  for (const point of [
    { x: 1, y: 1 },
    { x: 899, y: 1 },
    { x: 1, y: 699 },
    { x: 899, y: 699 }
  ]) {
    const menu = await openAt(point.x, point.y);
    const bounds = await menu.boundingBox();
    assert.ok(bounds.x >= 0 && bounds.y >= 0
      && bounds.x + bounds.width <= 901
      && bounds.y + bounds.height <= 701, "corner-anchored context menu must remain in the viewport");
    const title = menu.locator("p").first();
    assert.equal(await title.getAttribute("title"), longName);
    assert.equal(await title.evaluate((element) => getComputedStyle(element).textOverflow), "ellipsis");
    await menu.press("Escape");
    await menu.waitFor({ state: "detached" });
  }

  await page.setViewportSize({ width: 900, height: 280 });
  // The focused virtual row must remain reachable after ResizeObserver has
  // applied the new height, before sending a contextmenu to that row.
  await page.waitForFunction((name) => {
    const list = document.querySelector('[data-shared-file-list-source="browse"]');
    const id = list?.getAttribute("aria-activedescendant");
    const row = id && document.getElementById(id);
    if (!list || !row || row.getAttribute("data-file-entry-name") !== name) return false;
    const box = list.getBoundingClientRect();
    const entry = row.getBoundingClientRect();
    return box.height > 0 && box.bottom <= innerHeight + 1 && entry.top < box.bottom && entry.bottom > box.top;
  }, longName);
  const scrollingMenu = await openAt(899, 279);
  const scrollMetrics = await scrollingMenu.evaluate((element) => ({
    clientHeight: element.clientHeight,
    scrollHeight: element.scrollHeight,
    overflowY: getComputedStyle(element).overflowY
  }));
  assert.equal(scrollMetrics.overflowY, "auto");
  assert.ok(scrollMetrics.scrollHeight > scrollMetrics.clientHeight, "long menu must scroll in a short viewport");
  await scrollingMenu.evaluate((element) => { element.scrollTop = element.scrollHeight; });
  assert.ok(await scrollingMenu.evaluate((element) => element.scrollTop > 0));
  await page.keyboard.press("Home");
  const menuItems = scrollingMenu.getByRole("menuitem");
  assert.equal(await menuItems.first().evaluate((element) => element === document.activeElement), true);
  await page.keyboard.press("ArrowDown");
  assert.equal(await menuItems.nth(1).evaluate((element) => element === document.activeElement), true);
  await page.keyboard.press("ArrowUp");
  assert.equal(await menuItems.first().evaluate((element) => element === document.activeElement), true);
  await page.keyboard.press("End");
  assert.equal(await menuItems.last().evaluate((element) => element === document.activeElement), true);
  await page.keyboard.press("Home");
  await page.keyboard.press("Enter");
  await pane.getByText(/Cannot open this file/).first().waitFor();
  assert.equal(await page.getByRole("menu").count(), 0);

  // Outside pointer and page navigation both dismiss the menu.
  await page.setViewportSize({ width: 900, height: 700 });
  const outsideMenu = await openAt(450, 350);
  await page.mouse.click(10, 10);
  await outsideMenu.waitFor({ state: "detached" });
  await openAt(450, 350);
  await page.locator(".zc-sidebar").getByRole("button", { name: "Overview", exact: true }).click();
  await page.waitForFunction(() => !document.querySelector("[role=menu]"));
  await page.locator(".zc-sidebar").getByRole("button", { name: "Files", exact: true }).click();
  await pane.getByRole("button", { name: "Edit path (Ctrl/Cmd+L)", exact: true }).click();
  await pathInput.fill("C:/U3/Finder/Documents/Workspace");
  await pathInput.press("Enter");
  await longRow.waitFor();

  // Browser theme emulation checks shared menu tokens only; it is not native
  // Windows or macOS acceptance.
  await page.evaluate(() => {
    localStorage.setItem("zc-theme", "dark");
    window.dispatchEvent(new StorageEvent("storage", { key: "zc-theme", newValue: "dark" }));
  });
  await page.waitForFunction(() => document.documentElement.classList.contains("dark"));
  const darkRow = pane.locator("[data-file-entry-name]").first();
  await darkRow.click({ button: "right" });
  const darkMenu = page.getByRole("menu");
  await darkMenu.waitFor();
  await darkMenu.getByRole("menuitem", { name: "Windows system menu…", exact: true }).waitFor();
  const darkContextMenuBackground = await darkMenu.evaluate((element) => getComputedStyle(element).backgroundColor);
  assert.notEqual(darkContextMenuBackground, lightContextMenuBackground, "dark theme must apply its own menu surface token");
  const renameItem = darkMenu.getByRole("menuitem", { name: "Rename", exact: true });
  assert.equal(await renameItem.getAttribute("aria-keyshortcuts"), "F2");
  assert.equal(await renameItem.locator('kbd[aria-hidden="true"]').innerText(), "F2");
  await renameItem.click();
  const renameDialog = page.locator('[data-fm-dialog="name"]');
  await renameDialog.waitFor();
  assert.equal(await darkMenu.count(), 0, "dialog handoff removes the context menu before showing Rename");
  assert.equal(await page.evaluate(() => Boolean(document.elementFromPoint(innerWidth / 2, innerHeight / 2)?.closest('[role="dialog"]'))), true);
  await renameDialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await renameDialog.waitFor({ state: "detached" });
  // A typed path starts a new session, so its parent is outside that
  // session's breadcrumb chain. Exercise the same pane, not just its label.
  const enterPath = async (value) => {
    await page.keyboard.press("Control+l");
    await pathInput.fill(value);
    await pathInput.press("Enter");
    await pathInput.waitFor({ state: "hidden" });
  };
  const up = pane.getByRole("button", { name: "Up one level", exact: true });
  const atPath = (value) => pane.locator(".wb-pathbar[title=" + JSON.stringify(value) + "]").waitFor();
  await enterPath("C:/U3/Left/MoveFolder/nested");
  await pane.locator('[data-file-entry-name="payload.txt"]').waitFor();
  await page.keyboard.press("Alt+ArrowUp");
  await pane.locator('[data-file-entry-name="nested"]').waitFor();
  await page.keyboard.press("Alt+ArrowLeft");
  await pane.locator('[data-file-entry-name="payload.txt"]').waitFor();
  await page.keyboard.press("Alt+ArrowRight");
  await pane.locator('[data-file-entry-name="nested"]').waitFor();
  await page.setViewportSize({ width: 960, height: 720 });
  const deep = "C:/U3/" + "Long directory name/".repeat(9);
  await enterPath("//?/" + deep + "leaf");
  await atPath(deep + "leaf");
  assert.equal(await up.isEnabled(), true);
  assert.equal(await up.evaluate(button => {
    const rect = button.getBoundingClientRect();
    return button.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2));
  }), true, "Up must stay inside the path bar while the leaf is visible");
  await up.click();
  await atPath(deep.slice(0, -1));
  const ancestors = pane.locator(".browse-crumb-overflow");
  await ancestors.waitFor();
  assert.equal(await ancestors.locator("option").nth(2).innerText(), "C:\\U3");
  await ancestors.selectOption({ index: 2 });
  await atPath("C:/U3");
  await enterPath("//?/UNC/nas/Share/leaf");
  await atPath("\\\\nas\\Share\\leaf");
  await up.click();
  await atPath("\\\\nas\\Share\\");
  assert.equal(await up.isDisabled(), true, "do not traverse above a share");
  await page.screenshot({ path: path.join(output, "same-pane-up.png") });

  // Hold a cold route at the network boundary. Neither the header nor the
  // contents may switch to a placeholder and a newer click must win.
  let releaseSettings;
  const blocked = new Promise((resolve) => { releaseSettings = resolve; });
  await page.route("**/views/settings/SettingsView.tsx*", async (route) => {
    await blocked;
    await route.continue();
  }, { times: 1 });
  const nav = (id) => page.locator(`.zc-nav-item[data-nav-target="${id}"]`);
  try {
    await nav("settings").click();
    const previous = page.locator('.zc-app-workspace[aria-busy=true] main[data-workspace-view=library][inert]');
    await previous.waitFor({ timeout: 5000 });
    assert.equal(await nav("library").getAttribute("aria-current"), "page");
    await previous.locator('[data-pane-id]').first().waitFor({ state: "visible" });
    assert.equal(await previous.locator(".zc-delayed-loading:visible").count(), 0);
    await nav("scanner").click();
    await page.locator('main[data-workspace-view=scanner]:not([inert])').waitFor();
  } finally {
    releaseSettings();
  }
  await nav("settings").click();
  await page.locator('main[data-workspace-view=settings]:not([inert]) [data-settings-search] input').waitFor();
  await nav("library").click();
  await atPath("\\\\nas\\Share\\");
  assert.equal(await page.locator("[data-workspace-stage]").evaluate((stage) =>
    stage.getAnimations().some((animation) => animation.effect.getKeyframes().some((frame) => Number(frame.opacity) < 1))
  ), false, "returning to Files must not play a page fade");
  await enterPath("C:/U3/Left");
  const original = pane.locator('[data-file-entry-name="Document-003.txt"] [data-entry-name]');
  await original.click();
  await page.waitForTimeout(550);
  await original.click();
  const inline = page.locator(".fm-inline-rename");
  await inline.waitFor({ timeout: 3000 });
  assert.equal(await inline.evaluate(el => el.value.slice(el.selectionStart, el.selectionEnd)), "Document-003");
  await page.screenshot({ path: path.join(output, "inline-rename.png") });
  // Keep the renamed file inside the first virtual page in name order.
  await inline.fill("Document-003 renamed.txt");
  await inline.press("Enter");
  await pane.locator('[data-file-entry-name="Document-003 renamed.txt"]').waitFor({ timeout: 5000 });
  assert.equal(await original.count(), 0);

  assert.deepEqual(errors, []);
  console.log("PASS: P0-A, narrow and corner bounds, long filename, scroll, outside/Escape focus, Arrow/Home/End/Enter, page switch, dialog layering, light/dark theme and Windows browser profile. Native Windows/macOS GUI and macOS platform rendering UNVERIFIED.");
} finally {
  await browser.close();
  await server.close();
}
