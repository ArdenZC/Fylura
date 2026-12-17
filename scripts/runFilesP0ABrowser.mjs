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
  await folder.dblclick();
  await pane.locator('[data-file-entry-name="nested"]').waitFor();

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
  assert.deepEqual(errors, []);
  console.log("PASS: P0-A, narrow and corner bounds, long filename, scroll, outside/Escape focus, Arrow/Home/End/Enter, page switch, dialog layering, light/dark theme and Windows browser profile. Native Windows/macOS GUI and macOS platform rendering UNVERIFIED.");
} finally {
  await browser.close();
  await server.close();
}
