/**
 * v3.40 motion gate (PR 1).
 *
 * Verifies real browser behaviour instead of CSS string presence:
 * press → release, sidebar interpolation, tree width interpolation,
 * stable navigation, instant file selection and reduced-motion parity.
 */
import assert from "node:assert/strict";
import { chromium } from "playwright";
import { createServer } from "vite";

const server = await createServer({ root: process.cwd(), server: { host: "127.0.0.1", port: 0 } });
await server.listen();
const baseUrl = server.resolvedUrls?.local?.[0]?.replace(/\/$/u, "");
assert.ok(baseUrl, "vite server did not start");

const browser = await chromium.launch({ headless: true });
const failures = [];
let step = "start";

async function openPage(options = {}) {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    reducedMotion: options.reducedMotion ?? "no-preference"
  });
  const page = await context.newPage();
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32" });
    localStorage.setItem("zc-onboarding-complete", "true");
    localStorage.setItem("zc-language", "zh");
  });
  await page.goto(`${baseUrl}/?browser-mock=1&u3-folder-move=1`);
  await page.waitForTimeout(1500);
  return { page, context };
}

try {
  const { page, context } = await openPage();

  // Press / release on a control that does not change the sidebar state.
  const pressTarget = page.locator(".zc-sidebar .zc-nav-item").first();
  const pressBox = await pressTarget.boundingBox();
  assert.ok(pressBox, "nav item not found");
  await page.mouse.move(pressBox.x + pressBox.width / 2, pressBox.y + pressBox.height / 2);
  await page.mouse.down();
  await page.waitForTimeout(70);
  assert.equal(await pressTarget.getAttribute("data-zc-press"), "active");
  assert.notEqual(await pressTarget.evaluate((el) => getComputedStyle(el).transform), "none");
  await page.mouse.up();
  await page.waitForTimeout(340);
  assert.equal(await pressTarget.getAttribute("data-zc-press"), null);

  // Sidebar expanded → rail interpolation.
  step = "sidebar-rail";
  const toggle = page.locator(".zc-titlebar-toggle");
  const sidebar = page.locator(".zc-sidebar");
  const expandedWidth = await sidebar.evaluate((el) => el.getBoundingClientRect().width);
  const railWidth = await sidebar.evaluate((el) => parseFloat(getComputedStyle(el).getPropertyValue("--zc-sidebar-rail-width")));
  assert.ok(railWidth > 0 && railWidth < expandedWidth);
  await toggle.click();
  await page.waitForFunction(([rail, expanded]) => {
    const width = document.querySelector(".zc-sidebar")?.getBoundingClientRect().width ?? 0;
    return width > rail && width < expanded;
  }, [railWidth, expandedWidth], { timeout: 1500 });
  await page.waitForFunction((rail) => Math.round(document.querySelector(".zc-sidebar")?.getBoundingClientRect().width ?? 0) === rail, railWidth, { timeout: 1500 });
  const railText = await page.locator(".zc-nav-text").first().evaluate((el) => getComputedStyle(el).opacity);
  assert.equal(railText, "0", "rail text should fade rather than unmount");
  assert.ok(expandedWidth > 200);

  // Rail → hidden interpolation, sidebar stays mounted but inert.
  step = "sidebar-hidden";
  await toggle.click();
  await page.waitForFunction((rail) => {
    const width = document.querySelector(".zc-sidebar")?.getBoundingClientRect().width ?? 1;
    return width >= 0 && width < rail;
  }, railWidth, { timeout: 1500 });
  await page.waitForFunction(() => Math.round(document.querySelector(".zc-sidebar")?.getBoundingClientRect().width ?? -1) === 0, null, { timeout: 1500 });
  assert.equal(await sidebar.getAttribute("aria-hidden"), "true");
  assert.ok(await sidebar.evaluate((el) => el.hasAttribute("inert")));

  // Restore expanded for the file-library checks.
  await page.evaluate(() => document.querySelector(".zc-titlebar-toggle")?.click());
  await page.waitForTimeout(350);
  await page.locator(".zc-sidebar").getByRole("button", { name: "文件", exact: true }).click();
  await page.locator("[data-workbench-ready=true]").waitFor();
  await page.keyboard.press("Control+l");
  const address = page.locator("input:focus");
  await address.fill("C:/U3/Left");
  await address.press("Enter");
  await page.locator("[data-file-entry-name]").first().waitFor();

  // Tree width interpolation; the panel keeps its measured width while clipped.
  step = "tree-close";
  const treeToggle = page.locator("[data-file-library-nav-toggle]");
  const treeOpenWidth = await page.locator(".file-library-navigation-slot").evaluate((el) => el.getBoundingClientRect().width);
  const panelWidth = await page.locator(".file-library-navigation-panel").evaluate((el) => el.getBoundingClientRect().width);
  assert.ok(panelWidth > 0);
  await treeToggle.click();
  await page.waitForFunction((openWidth) => {
    const slot = document.querySelector(".file-library-navigation-slot");
    const width = slot?.getBoundingClientRect().width ?? -1;
    return width > 0 && width < openWidth;
  }, treeOpenWidth, { timeout: 1500 });
  const closingPanelWidth = await page.locator(".file-library-navigation-panel").evaluate((el) => el.getBoundingClientRect().width);
  assert.equal(closingPanelWidth, panelWidth, "tree contents must keep their full width while closing");
  await page.waitForFunction(() => document.querySelector(".file-library-navigation-slot")?.getBoundingClientRect().width === 0, null, { timeout: 1500 });
  await treeToggle.click();
  await page.waitForFunction((openWidth) => {
    const width = document.querySelector(".file-library-navigation-slot")?.getBoundingClientRect().width ?? 0;
    return width > 0 && width < openWidth;
  }, treeOpenWidth, { timeout: 1500 });
  assert.equal(await page.locator(".file-library-navigation-slot").getAttribute("aria-hidden"), "false");
  assert.equal(await page.locator(".file-library-navigation-panel").evaluate((el) => el.getBoundingClientRect().width),
    panelWidth, "tree contents must keep their full width while reopening");

  // File selection is instantaneous; the check mark animates separately.
  step = "file-selection";
  const row = page.locator(".shared-file-list [data-file-entry-name]").first();
  await row.locator("[data-row-select-toggle]").click();
  await page.waitForTimeout(20);
  const selection = await row.evaluate((el) => ({
    duration: getComputedStyle(el).transitionDuration,
    checked: el.querySelector(".shared-file-list-checkbox svg")?.getAnimations().map((animation) => animation.effect?.getTiming().duration) ?? []
  }));
  assert.equal(selection.duration, "0s");
  assert.ok(selection.checked.includes(260));

  // The view and panes must be fully visible on the first paint.
  step = "view-swap";
  await page.locator('[data-file-library-view="grid"]').click();
  await page.locator('.shared-file-grid').first().waitFor({ state: "visible" });
  await assertSteady(page.locator(".file-library-content-slot").first());

  // A change in column count must not replay entrance animations.
  step = "pane-layout";
  await page.locator("[data-pane-menu] .wb-pane-menu-trigger").click();
  await page.waitForTimeout(120);
  await page.locator("[data-pane-menu] .wb-seg button").filter({ hasText: /^2$/ }).first().click();
  const panes = page.locator(".wb-pane:visible");
  await panes.nth(1).waitFor();
  assert.equal(await panes.count(), 2);
  await assertSteady(panes);

  // The destination must be fully painted when its route is shown.
  step = "page-switch";
  await page.locator(".zc-sidebar").getByRole("button", { name: "整理文件", exact: true }).click();
  await assertSteady(page.locator('main[data-workspace-view="organize"] [data-workspace-stage]'));

  await context.close();

  // Reduced motion: no WAAPI, instant panel states, full functionality.
  step = "reduced-motion";
  const reduced = await openPage({ reducedMotion: "reduce" });
  const reducedPage = reduced.page;
  await reducedPage.locator(".zc-titlebar-toggle").click();
  await reducedPage.waitForTimeout(30);
  assert.equal(Math.round(await reducedPage.locator(".zc-sidebar").evaluate((el) => el.getBoundingClientRect().width)), railWidth);
  await reducedPage.locator(".zc-sidebar").getByRole("button", { name: "整理文件", exact: true }).click({ force: true });
  await assertSteady(reducedPage.locator('main[data-workspace-view="organize"] [data-workspace-stage]'));
  await reduced.context.close();
} catch (error) {
  failures.push(`${step}: ${error instanceof Error ? error.message : String(error)}`);
} finally {
  await browser.close();
  await server.close();
}

async function assertSteady(locator) {
  await locator.first().waitFor({ state: "visible" });
  const states = await locator.evaluateAll(elements => elements.map(element => ({
    opacity: getComputedStyle(element).opacity,
    transform: getComputedStyle(element).transform,
    animations: element.getAnimations().map(animation => animation.id)
  })));
  assert.ok(states.length > 0);
  for (const state of states) assert.deepEqual(state, { opacity: "1", transform: "none", animations: [] });
}

if (failures.length) {
  console.error("[v340-motion] FAIL\n" + failures.join("\n"));
  process.exit(1);
}
console.log("[v340-motion] PASS press/release, sidebar, tree, view, panes, selection, reduced motion");
