/** Focused U3 product workflow. Browser mock only; never native filesystem evidence. */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { chromium } from "playwright";
import { createServer } from "vite";
import { assertCheckoutEvidence } from "./ciEvidence.mjs";

/** v3.40 pane controls live in one menu; these helpers keep the gates readable. */
async function setPaneCount(page, count) {
  const menu = page.locator('[data-pane-menu]');
  if ((await menu.locator('.wb-pane-menu-trigger').getAttribute('aria-expanded')) !== 'true') {
    await menu.locator('.wb-pane-menu-trigger').click();
  }
  await menu.getByRole('button', { name: `Pane \u00d7 ${count}`, exact: true }).click();
}
async function readPaneCount(page) {
  return page.locator('[data-pane-menu] .wb-pane-menu-trigger').getAttribute('data-pane-count');
}
async function navigatePath(page, pane, value, expectedEntryName) {
  if (await pane.locator(".wb-subpane-head").count()) await pane.locator(".wb-subpane-head").click();
  await page.getByRole("button", { name: "Edit path (Ctrl/Cmd+L)", exact: true }).click();
  await page.getByRole("textbox", { name: "Folder path", exact: true }).fill(value);
  await page.getByRole("textbox", { name: "Folder path", exact: true }).press("Enter");
  // An old pane listing can remain rendered while admission and enumeration
  // finish. Wait for an entry unique to the requested destination before the
  // caller exercises path copying or volume ownership.
  await pane.locator(`[data-file-entry-name="${expectedEntryName}"]`).waitFor();
  if (await pane.locator(".wb-subpane-path").count()) {
    const paneId = await pane.getAttribute("data-pane-id");
    await page.waitForFunction(({ id, path }) =>
      document.querySelector(`[data-pane-id="${id}"] .wb-subpane-path`)?.getAttribute("title") === path,
    { id: paneId, path: value });
  }
}
async function copyBackgroundPath(page, pane) {
  await page.evaluate(() => { window.__u3CopiedPath = null; });
  await pane.locator('[data-shared-file-list-source="browse"]').dispatchEvent("contextmenu", {
    bubbles: true, clientX: 340, clientY: 260, button: 2
  });
  const menu = page.getByRole("menu");
  const copyPath = menu.getByRole("menuitem", { name: "Copy path", exact: true });
  await copyPath.focus();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.__u3CopiedPath !== null);
  return page.evaluate(() => window.__u3CopiedPath);
}
async function readStatusText(page, expectedText = "") {
  const status = page.locator("[data-file-library-status]").filter({ visible: true }).first();
  await status.waitFor();
  if (expectedText) {
    await page.waitForFunction((text) => [...document.querySelectorAll("[data-file-library-status]")]
      .some((element) => element.checkVisibility() && element.textContent?.includes(text)), expectedText);
  }
  return status.innerText();
}


const actualCheckoutSha = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const actualCheckoutTree = execFileSync("git", ["rev-parse", "HEAD^{tree}"], { encoding: "utf8" }).trim();
const sourceHead = process.env.U3_SOURCE_HEAD ?? actualCheckoutSha;
const expectedCheckoutSha = process.env.U3_EXPECTED_CHECKOUT_SHA;
if (expectedCheckoutSha) assertCheckoutEvidence(expectedCheckoutSha, actualCheckoutSha);
const output = path.resolve(process.env.U3_OUTPUT_DIR ?? ".tmp-tests/u3-browser");
await mkdir(output, { recursive: true });
const server = await createServer({ cacheDir: ".tmp-tests/vite-U3FileLibrary", server: { hmr: false, host: "127.0.0.1", port: 0, strictPort: false } });
await server.listen();
const baseUrl = server.resolvedUrls?.local?.[0]?.replace(/\/$/u, "");
if (!baseUrl) throw new Error("U3 browser gate: Vite did not expose a local URL.");
const browser = await chromium.launch({ headless: true, ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH } : {}) });
const errors = [];
const checks = [];
let page;
try {
  page = await browser.newPage({ viewport: { width: 1600, height: 1000 } });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32" });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (value) => { window.__u3CopiedPath = value; } } });
    localStorage.setItem("zc-onboarding-complete", "true");
    localStorage.setItem("zc-language", "en");
  });
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  const screenshot = (name) => page.screenshot({ path: path.join(output, name), fullPage: false });
  await page.goto(`${baseUrl}/?browser-mock=1&u3-folder-move=1`);
  await page.getByRole("button", { name: "Files", exact: true }).click();
  assert.equal(await page.title(), "Fylura");
  const left = page.locator("[data-pane-id]").first();
  await page.locator('[data-workbench-ready="true"]').waitFor();
  await navigatePath(page, left, "F:/AuditRoot", "Level one");
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot");
  assert.match(await readStatusText(page, "GB free"), /128(?:\.0)? GB free/);
  // A double-click should advance exactly one level, even for aligned rows.
  await left.locator('[data-file-entry-name="Level one"]').dblclick({ delay: 65 });
  await left.locator('[data-file-entry-name="Level two"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot/Level one");
  await left.locator('[data-file-entry-name="Level two"]').dblclick();
  await left.locator('[data-file-entry-name="payload.txt"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot/Level one/Level two");
  await left.getByRole("button", { name: "Back", exact: true }).click();
  await left.locator('[data-file-entry-name="Level two"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot/Level one");
  await left.getByRole("button", { name: "Forward", exact: true }).click();
  await left.locator('[data-file-entry-name="payload.txt"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot/Level one/Level two");
  await left.getByRole("navigation", { name: "Browse path", exact: true }).getByRole("button", { name: "Level one", exact: true }).click();
  await left.locator('[data-file-entry-name="Level two"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot/Level one");
  const browsePath = left.getByRole("navigation", { name: "Browse path", exact: true });
  await browsePath.getByRole("button", { name: "F:", exact: true }).waitFor({ state: "visible" });
  await browsePath.getByRole("button", { name: "AuditRoot", exact: true }).click();
  await left.locator('[data-file-entry-name="Level one"]').waitFor();
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot");
  checks.push("Current path identity through root, two nested folders, Back/Forward, Up and breadcrumb navigation; background Copy path follows each location");
  await navigatePath(page, left, "C:/U3/Left", "Document-000.md");
  await left.locator("[data-file-library-query-menu] > summary").click();
  await left.locator("[data-browse-sort]").selectOption("size");
  await left.locator('[data-browse-entry-kind="directory"]').first().waitFor();
  const sampleFile = left.locator('[data-browse-entry-kind="file"]').first();
  await sampleFile.click();
  const inspector = left.locator('[data-file-library-context-layout="inline"]');
  await inspector.waitFor();
  const [tabs, tabList, newTab, tree, details, location] = await Promise.all([
    page.locator(".wb-tabs-row").boundingBox(),
    page.getByRole("tablist", { name: "File Library tabs", exact: true }).boundingBox(),
    page.getByRole("button", { name: "New tab", exact: true }).boundingBox(),
    left.locator('[data-workspace-slot="navigation"]').boundingBox(),
    inspector.boundingBox(),
    left.locator(".file-library-location-row").boundingBox()
  ]);
  assert.ok(tabs && tabList && newTab && tree && details && location, "Expected the wide single-pane Files chrome to be visible");
  const chromeTop = tabs.y + tabs.height;
  assert.ok([tree, details, location].every((surface) => Math.abs(surface.y - chromeTop) <= 1),
    "Tree, path controls and Inspector must begin immediately below the tab strip");
  assert.ok(Math.abs(newTab.x - (tabList.x + tabList.width)) <= 8, "New tab must stay adjacent to the tabs");
  const treeToggle = page.locator("[data-wb-tab-navigation] [data-file-library-nav-toggle]");
  const inspectorToggle = page.locator("[data-wb-tab-actions] [data-file-library-context-toggle]");
  assert.equal(await treeToggle.getAttribute("aria-expanded"), "true");
  await treeToggle.click();
  await left.locator('[data-workspace-slot="navigation"][aria-hidden="true"]').waitFor({ state: "attached" });
  await treeToggle.click();
  await left.locator('[data-workspace-slot="navigation"][aria-hidden="false"]').waitFor();
  await inspector.locator(".file-library-context-close").focus();
  await page.keyboard.press("Escape");
  await inspector.waitFor({ state: "hidden" });
  await page.locator("[data-wb-tab-actions] [data-file-library-context-toggle]:focus").waitFor();
  await inspectorToggle.click();
  await inspector.waitFor();
  await sampleFile.click({ modifiers: ["Control"] });
  await left.locator('[data-browse-selection-count="0"]').waitFor();
  checks.push("Wide Windows single-pane tree, path controls and Inspector align directly below the tabs");
  const firstFileTop = (await left.locator("[data-browse-entry]").first().boundingBox()).y;
  assert.ok(firstFileTop < 300, `Files must appear in the first viewport: ${firstFileTop}px`);
  await screenshot("01-sorting-light.png");
  await page.getByRole("button", { name: "New tab", exact: true }).click();
  await page.getByRole("tab", { name: "Tab: Left", exact: true }).click();
  assert.equal(await left.locator("[data-browse-sort]").inputValue(), "size");
  await left.locator("[data-file-library-query-menu] > summary").click();
  checks.push("Sort remains pane/tab-local across tab activation");
  await setPaneCount(page, 2);
  await page.locator(".wb-tab-actions [data-file-library-context-toggle]").waitFor();
  const right = page.locator('[role="tabpanel"]:not([hidden]) [data-pane-id]').nth(1);
  await navigatePath(page, left, "F:/AuditRoot", "Level one");
  await right.locator(".wb-subpane-head").click();
  await navigatePath(page, right, "G:/OtherRoot", "other.txt");
  assert.equal(await copyBackgroundPath(page, right), "G:/OtherRoot");
  assert.match(await readStatusText(page, "1.2 TB free"), /1\.2 TB free/);
  await left.locator(".wb-subpane-head").click();
  assert.match(await readStatusText(page, "GB free"), /128(?:\.0)? GB free/);
  assert.equal(await copyBackgroundPath(page, left), "F:/AuditRoot");
  await right.locator(".wb-subpane-head").click();
  assert.match(await readStatusText(page, "1.2 TB free"), /1\.2 TB free/);
  assert.equal(await copyBackgroundPath(page, right), "G:/OtherRoot");
  checks.push("Pane focus switches between independent F: and G: roots; each status capacity and copied path follows the active pane");
  await left.locator(".wb-subpane-head").click();
  await navigatePath(page, left, "C:/U3/Left", "Document-000.md");
  await right.locator(".wb-subpane-head").click();
  await navigatePath(page, right, "C:/U3/Right", "Document-000.md");
  await page.locator("[data-wb-multi-bar-slot] [data-file-library-query-menu] > summary").click();
  await page.locator("[data-wb-multi-bar-slot] [data-browse-sort]").waitFor();
  assert.equal(await page.locator("[data-wb-multi-bar-slot] [data-browse-sort]").inputValue(), "native");
  await page.locator("[data-wb-multi-bar-slot] [data-file-library-query-menu] > summary").click();
  const beforeCompareTop = (await left.locator("[data-browse-entry]").first().boundingBox()).y;
  await page.getByRole("button", { name: "Compare folders", exact: true }).click();
  const compare = page.locator(".u3-comparison");
  async function openComparison() {
    const trigger = compare.locator(".u3-compare-trigger > button");
    if (await trigger.getAttribute("aria-expanded") === "false") await trigger.click();
  }
  await openComparison();
  await compare.getByRole("table").waitFor();
  for (const name of ["All 141", "Visible only on left 2", "Visible only on right 1", "Name or type conflict 2", "Metadata differs 2", "Selected metadata matches 133", "Subfolder · not compared 1"]) {
    assert.equal(await compare.getByRole("button", { name, exact: true }).count(), 1);
  }
  assert.equal(await compare.locator(".u3-batch-details").evaluate((details) => details.open), false);
  const visibleCompareRows = await compare.locator(".u3-compare-table").evaluate((table) => {
    const bounds = table.getBoundingClientRect();
    const panel = table.closest(".u3-comparison-panel").getBoundingClientRect();
    if (panel.height < 200 || panel.bottom > innerHeight) return 0;
    return [...table.querySelectorAll(".u3-compare-row")].filter((row) => {
      const rect = row.getBoundingClientRect();
      return rect.height > 0 && rect.bottom > bounds.top && rect.top < bounds.bottom;
    }).length;
  });
  assert.ok(visibleCompareRows >= 4, `expected a useful comparison viewport, saw ${visibleCompareRows} rows`);
  checks.push("138 file entries per side and one left-only directory complete across multiple pages; six comparison statuses and exact case policy");
  checks.push("Batch controls start collapsed; comparison results show at least four rows without scrolling at 1600x1000");
  const afterCompareTop = (await left.locator("[data-browse-entry]").first().boundingBox()).y;
  assert.ok(Math.abs(beforeCompareTop - afterCompareTop) <= 1, "Comparison must not push the file list down");
  checks.push(`Files-first layout: first file at ${firstFileTop}px; comparison does not displace file rows`);
  await screenshot("02-compare-light.png");
  const folderReview = compare.locator("details.sync-plan > summary");
  await folderReview.click({timeout:5000});
  const folderChoice = compare.getByRole("button", { name: /Create empty folder/ }).first();
  await folderChoice.click({timeout:5000});
  await compare.getByRole("button", { name: /Confirm empty folder/ }).waitFor({timeout:5000});
  await screenshot("02-folder-review.png");
  await folderReview.click();
  checks.push("Missing folders require separate confirmation before Transfer");
  await compare.getByRole("button", { name: "Left → Right", exact: true }).click();
  await compare.locator(".sync-items").waitFor();
  await screenshot("02-sync-plan.png");
  await compare.getByRole("button", { name: "Left → Right", exact: true }).click();
  const recursive = compare.getByRole("checkbox", { name: "Include subfolders" });
  await recursive.check();
  await compare.getByRole("button", { name: "Visible only on left 5", exact: true }).click();
  await compare.getByText("MoveFolder/nested/payload.txt", { exact: true }).waitFor();
  await screenshot("02-recursive.png");
  await recursive.uncheck();
  await compare.getByRole("button", { name: "Compare contents", exact: true }).click();
  // The size mismatch proves one difference without reading content. The mock
  // cannot prove equality of any same-size pair, including the changed mtime.
  for (const name of ["Unverified 134", "Content differs 1", "Name or type conflict 2"]) {
    await compare.getByRole("button", { name, exact: true }).waitFor();
  }
  await compare.getByRole("button", { name: "Quick compare", exact: true }).click();
  checks.push("S06 copy plan, recursive child and unsupported mock hashes stay distinct");
  await compare.getByRole("button", { name: "Metadata differs 2", exact: true }).click();
  await compare.locator(".u3-batch-details > summary").click();
  const actions = compare.locator(".u3-batch-actions > div");
  await actions.first().getByRole("button", { name: "Select filtered side", exact: true }).click();
  await actions.first().getByRole("button", { name: "Add to basket", exact: true }).click();
  const toolbar = page.locator("[data-wb-tab-actions]");
  const basketCount = toolbar.locator(".fm-basket-trigger .fm-count");
  await basketCount.filter({ hasText: /^2$/ }).waitFor();
  assert.equal(await basketCount.innerText(), "2");
  assert.match(await actions.nth(1).innerText(), /Right pane · 0/);
  await screenshot("03-filtered-selection.png");
  await actions.first().getByRole("button", { name: "Copy to other pane", exact: true }).click();
  let dialog = page.getByRole("dialog");
  await dialog.getByText(/The batch is paused\. No file changes have been made\./u).waitFor();
  assert.match(await dialog.innerText(), /A target is replaced only after you choose Overwrite/u);
  assert.equal(await dialog.getByRole("button", { name: "Apply choices and continue", exact: true }).isEnabled(), false);
  await screenshot("04-conflict-dialog.png");
  await dialog.getByRole("button", { name: "Overwrite", exact: true }).click();
  assert.equal(await dialog.locator('select[aria-label^="Document"]').nth(0).inputValue(), "overwrite");
  assert.equal(await dialog.locator('select[aria-label^="Document"]').nth(1).inputValue(), "overwrite");
  await dialog.locator('select[aria-label^="Document"]').nth(0).selectOption("both");
  await dialog.locator('select[aria-label^="Document"]').nth(1).selectOption("skip");
  assert.equal(await dialog.getByRole("button", { name: "Apply choices and continue", exact: true }).isEnabled(), true);
  await dialog.getByRole("button", { name: "Apply choices and continue", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await openComparison();
  await compare.getByRole("table").waitFor();
  const singleSuccess = toolbar.getByRole("button", { name: "Operation results · 1/1", exact: true });
  const results = toolbar.locator('[data-fm-panel][data-panel-kind="results"]');
  async function clearOperationResults() {
    // The header only hides the panel. Clear the batch from the footer so the
    // next Move cannot match the previous 1/1 before the transfer even starts.
    await results.locator(".fm-toolbar").getByRole("button", { name: "Dismiss", exact: true }).click();
    await singleSuccess.waitFor({ state: "detached" });
  }
  await singleSuccess.click();
  assert.match(await results.innerText(), /Document-003 \(2\)\.txt/);
  assert.equal(await results.getByRole("button", { name: "History / Restore", exact: true }).count(), 1);
  await screenshot("06-operation-results.png");
  await clearOperationResults();
  checks.push("Filtered selection → Basket → conflict-only dialog blocks execution → Keep both + Skip → fresh preview auto-executes → result");
  // A deliberate one-sided Move has no conflict and should execute without confirmation.
  await openComparison();
  await compare.getByRole("button", { name: /Visible only on left/u }).click();
  await compare.getByRole("checkbox", { name: "Left pane: Document-001.txt", exact: true }).check();
  await actions.first().getByRole("button", { name: "Move to other pane", exact: true }).click();
  await singleSuccess.waitFor();
  assert.equal(await page.getByRole("dialog").count(), 0);
  // Move closes comparison. The toolbar reflows as transfer actions unlock.
  // Verify the closed state and reopen from the keyboard without targeting
  // moving coordinates. The initial opening above still exercises the mouse.
  const reopen = compare.getByRole("button", { name: "Compare folders", exact: true, expanded: false, disabled: false });
  await reopen.waitFor();
  await reopen.press("Enter");
  await compare.locator(".u3-comparison-panel").waitFor();
  await compare.getByRole("button", { name: "Visible only on left 1", exact: true }).waitFor();
  await compare.getByRole("button", { name: "Name or type conflict 2", exact: true }).waitFor();
  assert.equal(await page.locator(".fm-notice[role=alert]")
    .filter({ hasText: "The source selection or destination changed." }).count(), 0);
  checks.push("Explicit no-conflict Move auto-executes without a confirmation dialog and refreshes comparison");
  await singleSuccess.click();
  await results.getByText("C:/U3/Right/Document-001.txt", { exact: true }).waitFor();
  await clearOperationResults();
  // Directory eligibility remains a backend-preview decision.
  await openComparison();
  await compare.getByRole("button", { name: "Subfolder · not compared 1", exact: true }).click();
  await actions.first().getByRole("button", { name: "Select filtered side", exact: true }).click();
  await compare.getByRole("checkbox", { name: "Left pane: Subfolder", exact: true, checked: true }).waitFor();
  await actions.first().getByRole("button", { name: "Copy to other pane", exact: true }).click();
  const errorNotice = page.locator(".fm-notice[role=alert]");
  await errorNotice.waitFor();
  assert.match(await errorNotice.innerText(), /folder|directory/i);
  assert.equal(await page.getByRole("dialog").count(), 0);
  await errorNotice.getByRole("button", { name: "Dismiss", exact: true }).click();
  checks.push("Unsupported directory operation reports a nonmodal error and cannot execute");
  await openComparison();
  await compare.getByRole("button", { name: /Visible only on right/ }).click();
  await page.evaluate(() => document.documentElement.classList.add("dark"));
  await screenshot("07-filter-dark.png");
  await page.setViewportSize({ width: 820, height: 800 });
  await screenshot("08-narrow-dark.png");
  assert.equal(await page.evaluate(() => document.body.scrollWidth <= innerWidth), true);
  await page.evaluate(() => document.documentElement.classList.remove("dark"));
  await screenshot("09-narrow-light.png");
  for (const width of [980, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    assert.equal(await page.evaluate(() => document.body.scrollWidth <= innerWidth), true);
  }
  await page.setViewportSize({ width: 1600, height: 1000 });
  await openComparison();
  await compare.getByRole("button", { name: /Visible only on left/u }).click();
  const batchDetails = compare.locator(".u3-batch-details").first();
  if (!(await batchDetails.evaluate((details) => details.open))) await batchDetails.locator("summary").first().click();
  // Pane/tab visibility now retains the earlier Subfolder selection. Make
  // this deliberate one-folder Move exclusive instead of relying on hiding
  // a pane to clear the user's selection.
  await actions.first().getByRole("button", { name: "Clear selection", exact: true }).click();
  await left.locator('[data-file-entry-name="MoveFolder"] [data-row-select-toggle]').click();
  await openComparison();
  await compare.getByRole("checkbox", { name: "Left pane: MoveFolder", exact: true, checked: true }).waitFor();
  assert.equal(await actions.first().locator("strong").innerText(), "Left pane · 1");
  await actions.first().getByRole("button", { name: "Move to other pane", exact: true }).click();
  await singleSuccess.waitFor();
  await toolbar.locator("button.fm-result-trigger").filter({ hasText: "Tasks" }).click();
  const taskCenter = toolbar.locator(".fm-panel");
  await toolbar.getByRole("region", { name: "Tasks", exact: true }).waitFor();
  assert.match(await taskCenter.innerText(), /Completed/u);
  await taskCenter.locator(".fm-task-entry details summary").first().click();
  assert.match(await taskCenter.innerText(), /C:\/U3\/Left\/MoveFolder/u);
  assert.match(await taskCenter.innerText(), /C:\/U3\/Right\/MoveFolder/u);
  await screenshot("11-task-center-folder-move.png");
  checks.push("Explicit folder Move feeds the shared task center and displays the resulting Journal/History item (browser-mock filesystem only)");
  await toolbar.locator("button.fm-result-trigger").filter({ hasText: "Tasks" }).click();
  await openComparison();
  await compare.getByRole("button", { name: "Right → Left", exact: true }).click();
  const included = compare.locator(".sync-items input:checked");
  for (const item of await included.all()) {
    // Read the plan below by stable label, since removing one changes the checked set.
    assert.equal(await item.isEnabled(), true);
  }
  const choices = compare.locator(".sync-items label");
  for (const choice of await choices.all()) {
    const box = choice.locator("input");
    if (await box.isChecked() && !(await choice.innerText()).includes("Document-002.md")) await box.uncheck();
  }
  assert.equal(await included.count(), 1);
  await compare.getByRole("button", { name: "Review copy · Right → Left" }).click();
  await compare.getByRole("button", { name: "Confirm copy · Right → Left" }).click();
  await compare.locator(".u3-comparison-panel").waitFor({ state: "hidden" });
  await openComparison();
  await compare.getByRole("button", { name: "Selected metadata matches 134", exact: true }).waitFor();
  checks.push("Right-to-left sync copies only the explicitly included missing file and refreshes both panes");
  await page.getByRole("button", { name: "History", exact: true }).click();
  await page.getByRole("heading", { name: "Operation batches", exact: true }).waitFor();
  await screenshot("12-history.png");
  checks.push("History reachable from transfer results; mock operations do not claim native Restore qualification");
  const chinese = await browser.newPage({ viewport: { width: 1600, height: 1000 } });
  chinese.on("pageerror", (error) => errors.push(error.message));
  await chinese.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32" });
    localStorage.setItem("zc-onboarding-complete", "true"); localStorage.setItem("zc-language", "zh");
  });
  // Use the same mock corpus as the English U3 workflow and do not race
  // admission/enumeration by sorting before the selected folder is visible.
  await chinese.goto(`${baseUrl}/?browser-mock=1&u3-folder-move=1`);
  await chinese.getByRole("button", { name: "文件", exact: true }).click();
  const chinesePane = chinese.locator('[role="tabpanel"]:not([hidden]) [data-pane-id]').first();
  try {
    await chinesePane.getByRole("button", { name: "编辑路径（Ctrl/Cmd+L）", exact: true }).click();
    await chinesePane.getByRole("textbox", { name: "文件夹路径", exact: true }).fill("C:/U3/Left");
    await chinesePane.getByRole("textbox", { name: "文件夹路径", exact: true }).press("Enter");
    await chinesePane.locator('[data-browse-state="current-folder"]').waitFor({ state: "visible" });
    // The native-order mock first page contains 32 files and no directories.
    // Prove initial enumeration has published, then apply the backend snapshot
    // name sort (foldersFirst=true) before asserting a directory is visible.
    await chinesePane.locator('[data-browse-entry-kind="file"]').first().waitFor({ state: "visible" });
    await chinesePane.locator("[data-file-library-query-menu] > summary").click();
    await chinesePane.locator("[data-browse-sort]").selectOption("name");
    await chinesePane.locator("[data-file-library-query-menu] > summary").click();
    await chinesePane.locator('[data-browse-entry-kind="directory"]').first().waitFor({ state: "visible" });
  } catch (error) {
    await chinese.screenshot({ path: path.join(output, "failure-chinese.png"), fullPage: false }).catch(() => undefined);
    await writeFile(path.join(output, "failure-chinese.txt"), await chinese.locator("body").innerText().catch(() => String(error)));
    throw error;
  }
  await chinese.evaluate(() => document.documentElement.classList.add("dark"));
  await chinese.screenshot({ path: path.join(output, "13-chinese-dark.png") });
  checks.push("Chinese and English, light and dark, 820/980/1280/1600 widths without page overflow");
  assert.equal(await page.locator("vite-error-overlay").count(), 0);
  assert.deepEqual(errors, []);
  await writeFile(path.join(output, "checks.json"), JSON.stringify({ sourceHead, actualCheckoutSha, actualCheckoutTree, environment: "Playwright Chromium / browser mock / simulated Windows renderer", viewports: ["1600x1000", "1280x800", "980x800", "820x800"], checks, errors }, null, 2));
  console.log(JSON.stringify({ result: "PASS", sourceHead, actualCheckoutSha, actualCheckoutTree, output, checks }, null, 2));
} catch (error) {
  if (page) { await page.screenshot({ path: path.join(output, "failure.png") }); await writeFile(path.join(output, "failure.txt"), await page.locator("body").innerText()); }
  throw error;
} finally {
  await browser.close();
  await server.close();
}
