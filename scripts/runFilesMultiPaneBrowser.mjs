/** Files #553 browser fixture evidence only; native GUI belongs to #487. */
import { chromium } from 'playwright';
import { createServer } from 'vite';
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';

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
async function assertMarquee(page, pane) {
    const area = pane.locator('.shared-file-list');
    const first = area.locator('[data-file-entry-name="Document-000.md"]');
    await first.click();
    const r = await area.boundingBox();
    const x = r.x + 63, y = r.y + 2;
    const overlay = page.locator('.file-selection-marquee');
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 120, y + 115, { steps: 6 });
    await overlay.waitFor();
    const rect = await overlay.boundingBox();
    assert.ok(Math.abs(rect.x - x) <= 1 && Math.abs(rect.y - y) <= 1);
    await page.keyboard.press('Escape');
    await overlay.waitFor({ state: 'detached' });
    await page.mouse.up();
    assert.equal(await area.locator('[aria-selected=true]').count(), 1);
    assert.equal(await first.getAttribute('aria-selected'), 'true');

    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 145, r.y + r.height - 5, { steps: 6 });
    await page.waitForFunction(el => el.scrollTop > 300, await area.elementHandle());
    await page.mouse.up();
    await overlay.waitFor({ state: 'detached' });
    await area.evaluate(el => el.scrollTop = 0);
    await area.locator('[data-file-entry-name="Document-000.md"][aria-selected=true]').waitFor();
    await area.locator('[data-file-entry-name="Document-001.txt"][aria-selected=true]').waitFor();
    await first.click();
}
async function assertPortalOwnership(page) {
  const activeMoreSlot = page.locator('[data-wb-more-slot="active"]');
  const docked = page.locator('[data-file-management][data-compact-dock="true"]');
  const tabCtaHost = page.locator('[data-wb-tab-cta]');
  assert.equal(await tabCtaHost.count(), 1, 'the workbench should have one tab CTA host');
  await tabCtaHost.locator('[data-fm-primary-organize]').waitFor();
  assert.equal(await tabCtaHost.locator('[data-fm-primary-organize]').count(), 1, 'one focused toolbar CTA should occupy the tab slot');
  if (await docked.count()) {
    assert.equal(await activeMoreSlot.count(), 1, 'only the focused pane should expose the active More slot');
    await activeMoreSlot.locator('.fm-more-trigger').waitFor();
    assert.equal(await activeMoreSlot.locator('.fm-more-trigger').count(), 1, 'More should be mounted in the focused pane slot');
  }
}
async function openPaneMenu(page) {
  const menu = page.locator('[data-pane-menu]');
  if ((await menu.locator('.wb-pane-menu-trigger').getAttribute('aria-expanded')) !== 'true') {
    await menu.locator('.wb-pane-menu-trigger').click();
  }
  return menu;
}
async function focusPane(page, index) {
  const menu = await openPaneMenu(page);
  await menu.getByRole('button', { name: `Pane ${index}`, exact: true }).click();
}
async function setDestinationPane(page, paneId) {
  const menu = await openPaneMenu(page);
  // The destination picker keeps the menu open so the transfer action in the
  // same menu applies to it; choosing that action dismisses the menu.
  await menu.getByRole('combobox', { name: 'Transfer destination pane', exact: true }).selectOption(paneId);
}
// Delay the real browser-mock response until the shared path bar has moved
// to another pane. Do not supply a path or change any transfer result.
async function holdPaneLocation(page, path) {
  return page.evaluateHandle(async (path) => {
    const { fileManagementApi } = await import('/src/api/fileManagementApi.ts');
    const read = fileManagementApi.fileLibraryPlaces;
    const gate = { waiting: false };
    const held = new Promise(resolve => {
      gate.release = () => {
        fileManagementApi.fileLibraryPlaces = read;
        resolve();
      };
    });
    fileManagementApi.fileLibraryPlaces = async (request) => {
      const places = await read(request);
      if (request?.sessionId && places.some(place => place.current && place.routingHint === path)) {
        gate.waiting = true;
        await held;
      }
      return places;
    };
    return gate;
  }, path);
}
async function navigatePane(page, pane, path) {
  if (await pane.locator(".wb-subpane-head").count()) await pane.locator(".wb-subpane-head").click();
  await page.getByRole('button', { name: 'Edit path (Ctrl/Cmd+L)', exact: true }).click();
  const input = page.getByRole('textbox', { name: 'Folder path', exact: true });
  await input.fill(path);
  await input.press('Enter');
  await pane.locator('[data-file-entry-name]').first().waitFor();
}
async function openContextMenuForPane(page, pane, fileName) {
  const row = pane.locator(`[data-file-entry-name="${fileName}"]`).first();
  await row.waitFor();
  await row.click({ button: 'right' });
  const menu = page.getByRole('menu');
  await menu.waitFor();
  await page.waitForFunction(() => {
    const element = document.querySelector('[data-context-menu]');
    if (!element) return false;
    const rect = element.getBoundingClientRect();
    return rect.left >= 0 && rect.top >= 0
      && rect.right <= window.innerWidth + 1
      && rect.bottom <= window.innerHeight + 1;
  });
  assert.equal(await menu.locator('p').first().innerText(), fileName);
  const bounds = await menu.boundingBox();
  assert.ok(bounds.x >= 0 && bounds.y >= 0
    && bounds.x + bounds.width <= 1801
    && bounds.y + bounds.height <= 1101, 'pane context menu must remain inside the viewport');
  return menu;
}
async function readClipboard(page) {
  return page.evaluate(async () => {
    const { useFileManagementStore } = await import('/src/views/fileLibrary/management/fileManagementStore.ts');
    const clipboard = useFileManagementStore.getState().clipboard;
    return clipboard ? {
      action: clipboard.action,
      paths: clipboard.tickets.map((ticket) => ticket.path)
    } : null;
  });
}
async function readMockFolder(page, directory) {
  return page.evaluate(async (path) => {
    const { managementFixturePage } = await import('/src/api/fileManagementMock.ts');
    return managementFixturePage('context-menu-test', path, 'context-menu-test')?.map((entry) => entry.name) ?? [];
  }, directory);
}

const output = process.env.FILES_MULTIPANE_OUTPUT_DIR ?? path.join(tmpdir(), 'fylura-multipane');
await mkdir(output, { recursive: true });
const server = await createServer({ cacheDir: ".tmp-tests/vite-FilesMultiPane", server: { hmr: false, host: '127.0.0.1', port: 0, strictPort: false } });
await server.listen();
const browser = await chromium.launch({ headless: true, ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH } : {}) });
const page = await browser.newPage({ viewport: { width: 1800, height: 1100 } });
const errors = [];
page.on('pageerror', e => errors.push(e.message));
page.on('console', e => { if (e.type() === 'error')
    errors.push(e.text()); });
try {
    await page.addInitScript(() => { Object.defineProperty(navigator, 'platform', { get: () => 'Win32' }); localStorage.setItem('zc-onboarding-complete', 'true'); localStorage.setItem('zc-language', 'en'); });
    await page.goto(server.resolvedUrls.local[0] + '?browser-mock=1&u3-folder-move=1');
    await page.getByRole('button', { name: 'Files', exact: true }).click();
    await page.locator('[data-workbench-ready="true"]').waitFor();
    assert.equal(await page.title(), 'Fylura');
    const panes = page.locator('[role="tabpanel"]:not([hidden]) [data-pane-id]');
    await navigatePane(page, panes.nth(0), 'C:/U3/Left');
    assert.equal(await readPaneCount(page), '1');
    await assertPortalOwnership(page);
    const filter = page.getByLabel('Filter folder', { exact: true });
    await filter.fill('no-such-file-331');
    const empty = panes.first().locator('[data-browse-empty]');
    const clear = empty.getByRole('button', { name: 'Clear filters' });
    await clear.waitFor();
    assert.match(await empty.innerText(), /No items match your filters/);
    await empty.click({ button: 'right', position: { x: 8, y: 8 } });
    const background = page.getByRole('menu');
    await background.waitFor();
    await background.press('Escape');
    await empty.locator('button:focus').waitFor();
    await page.keyboard.press('Enter');
    await panes.first().locator('[data-file-entry-name="Document-000.md"]').waitFor();
    assert.equal(await filter.inputValue(), '');
    await assertMarquee(page, panes.first());
    await page.keyboard.press('Control+l');
    const pathInput = page.getByRole('textbox', { name: 'Folder path', exact: true });
    await pathInput.fill('C:/not-submitted');
    await pathInput.press('Escape');
    await page.locator('.wb-pathbar button:focus').waitFor();
    await page.keyboard.press('Control+l');
    assert.equal(await pathInput.inputValue(), 'C:/U3/Left');
    await pathInput.press('Escape');

    const divider = panes.first().locator('.shared-file-list-column-resize').first();
    const before = await divider.boundingBox();
    const widths = () => page.evaluate(() => localStorage.getItem('fylura.files.listColumnWidths'));
    const saved = await widths();
    const x = before.x + before.width / 2;
    const y = before.y + before.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x - 28, y, { steps: 4 });
    assert.ok((await divider.boundingBox()).x < before.x - 20);
    await page.keyboard.press('Escape');
    await page.mouse.up();
    assert.equal((await divider.boundingBox()).x, before.x);
    assert.equal(await widths(), saved);

    let contextMenu = await openContextMenuForPane(page, panes.nth(0), 'Document-000.md');
    const menuItems = contextMenu.getByRole('menuitem', { disabled: false });
    await menuItems.nth(1).hover();
    assert.ok(await menuItems.nth(1).evaluate(item => document.activeElement === item));
    await page.setViewportSize({ width: 760, height: 470 });
    await page.keyboard.press('End');
    await page.waitForFunction(() => {
        const menu = document.querySelector('[data-context-menu]');
        const rect = menu?.getBoundingClientRect();
        return rect && rect.left >= 7 && rect.top >= 7 && rect.right <= innerWidth - 7 &&
            rect.bottom <= innerHeight - 7 && menu.contains(document.activeElement) &&
            !document.querySelector('[aria-modal="true"]');
    });
    assert.ok(await menuItems.last().evaluate(item => document.activeElement === item && item.getBoundingClientRect().bottom <= innerHeight));
    await page.keyboard.press('Escape');
    await contextMenu.waitFor({ state: 'detached' });
    await page.setViewportSize({ width: 1800, height: 1100 });
    const previewRow = panes.first().locator('[data-file-entry-name="Document-000.md"]');
    await previewRow.click();
    const listedSize = await previewRow.locator('.shared-file-list-size').innerText();
    await page.keyboard.press('Space');
    const preview = page.locator('[data-preview-host="zen-floating"]');
    await preview.locator('[data-preview-details-toggle]').click();
    const facts = preview.locator('[data-preview-details-facts]');
    await facts.getByText('Basic information only', { exact: true }).waitFor();
    assert.equal(await facts.locator('div').filter({ hasText: 'Size' }).locator('dd').innerText(), listedSize);
    await page.keyboard.press('Escape');
    await preview.waitFor({ state: 'detached' });
    await panes.first().locator('.shared-file-list:focus').waitFor();
    for (const count of [2, 3, 4]) {
        await setPaneCount(page, count);
        assert.equal(await readPaneCount(page), String(count));
        const index = count - 1;
        await navigatePane(page, panes.nth(index), count === 2 || count === 4 ? 'C:/U3/Right' : 'C:/U3/Left');
        await assertPortalOwnership(page);
        if (count === 2) {
            const smart = page.locator('[data-nav-sec="smart"]:visible');
            const header = smart.locator('.zc-nav-collapse-head');
            await header.click();
            await smart.getByRole('button', { name: 'Name contains .mp4' }).click();
            await smart.getByRole('button', { name: 'Name contains .zip' }).click();
            assert.equal(await filter.inputValue(), '.zip');
            const document = '[data-file-entry-name="Document-000.md"]';
            await panes.nth(1).locator(document).waitFor({ state: 'hidden' });
            assert.ok(await panes.first().locator(document).isVisible());
            await focusPane(page, 1);
            assert.equal(await filter.inputValue(), '');
            await focusPane(page, 2);
            assert.equal(await filter.inputValue(), '.zip');
            const clearFilter = smart.getByRole('button', { name: 'Clear', exact: true });
            await clearFilter.click();
            await panes.nth(1).locator(document).waitFor();
            assert.equal(await filter.inputValue(), '');
            assert.ok(await clearFilter.isDisabled());
            await header.click();
        }
        contextMenu = await openContextMenuForPane(page, panes.nth(index), 'Document-000.md');
        await contextMenu.press('Escape');
        await contextMenu.waitFor({ state: 'detached' });
        await panes.nth(index).locator('.shared-file-list:focus').waitFor();
    }
    // Context actions must follow the pane that opened the menu, even when a
    // different pane held focus immediately before the right-click.
    const leftPane = panes.nth(0);
    const rightPane = panes.nth(3);
    await leftPane.locator('[data-file-entry-name="Document-003.txt"]').click();
    assert.equal(await leftPane.getAttribute('data-focused'), 'true');
    await assertPortalOwnership(page);
    contextMenu = await openContextMenuForPane(page, rightPane, 'Document-000.md');
    assert.equal(await rightPane.getAttribute('data-focused'), 'true');
    await assertPortalOwnership(page);
    await contextMenu.getByRole('menuitem', { name: 'Rename', exact: true }).click();
    const renameDialog = page.locator('[data-fm-dialog="name"]');
    await renameDialog.waitFor();
    // ModalPortal moves focus on the next frame. Keep testing real keyboard input.
    const renameInput = renameDialog.locator('input');
    await renameDialog.locator('input:focus').waitFor();
    assert.equal(await renameInput.inputValue(), 'Document-000.md');
    assert.deepEqual(await renameInput.evaluate(el => [el.selectionStart, el.selectionEnd]), [0, 12]);
    const submitRename = renameDialog.locator('button[type=submit]');
    assert.ok(await submitRename.isDisabled());
    await page.keyboard.type('New name');
    assert.equal(await renameInput.inputValue(), 'New name.md');
    assert.ok(await submitRename.isEnabled());
    assert.equal(await page.getByRole('menu').count(), 0);
    await renameDialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await renameDialog.waitFor({ state: 'detached' });
    await rightPane.locator('.shared-file-list:focus').waitFor();

    contextMenu = await openContextMenuForPane(page, rightPane, 'Document-002.md');
    await contextMenu.getByRole('menuitem', { name: 'Copy', exact: true }).click();
    await page.waitForFunction(async () => {
        const { useFileManagementStore } = await import('/src/views/fileLibrary/management/fileManagementStore.ts');
        return useFileManagementStore.getState().clipboard?.tickets.length === 1;
    });
    assert.deepEqual(await readClipboard(page), { action: 'copy', paths: ['C:/U3/Right/Document-002.md'] });
    contextMenu = await openContextMenuForPane(page, rightPane, 'Document-002.md');
    await contextMenu.getByRole('menuitem', { name: 'Cut', exact: true }).click();
    await page.waitForFunction(async () => {
        const { useFileManagementStore } = await import('/src/views/fileLibrary/management/fileManagementStore.ts');
        return useFileManagementStore.getState().clipboard?.action === 'move';
    });
    assert.deepEqual(await readClipboard(page), { action: 'move', paths: ['C:/U3/Right/Document-002.md'] });
    contextMenu = await openContextMenuForPane(page, leftPane, 'Document-003.txt');
    assert.equal(await leftPane.getAttribute('data-focused'), 'true');
    await contextMenu.getByRole('menuitem', { name: 'Paste', exact: true }).click();
    await page.getByText('Operation results · 1/1', { exact: true }).first().waitFor();
    const leftNames = await readMockFolder(page, 'C:/U3/Left');
    const rightNames = await readMockFolder(page, 'C:/U3/Right');
    assert.ok(leftNames.includes('Document-002.md'), `context Paste must target C:/U3/Left; found ${leftNames.slice(0, 8).join(', ')}`);
    assert.ok(!rightNames.includes('Document-002.md'), 'context Cut must remove the source from C:/U3/Right');

    await setPaneCount(page, 4);
    await navigatePane(page, panes.nth(0), 'C:/U3/Left');
    await navigatePane(page, panes.nth(1), 'C:/U3/Right');
    await navigatePane(page, panes.nth(2), 'C:/Pane3');
    const locationGate = await holdPaneLocation(page, 'C:/Pane4');
    try {
        await navigatePane(page, panes.nth(3), 'C:/Pane4');
        await panes.nth(3).locator('[data-file-entry-name="notes.md"]').waitFor();
        await page.waitForFunction(gate => gate.waiting, locationGate);
        assert.equal(await panes.count(), 4);
        await panes.first().locator(".wb-subpane-head").click();
        await panes.first().and(page.locator('[data-focused="true"]')).waitFor();
    } finally {
        await locationGate.evaluate(gate => gate.release());
        await locationGate.dispose();
    }
    const sharedToolbar = page.locator("[data-wb-multi-bar-slot]");
    await sharedToolbar.locator('[data-file-library-query-menu] > summary').click();
    await sharedToolbar.locator('[data-browse-sort]').selectOption('size');
    await sharedToolbar.locator('[data-file-library-query-menu] > summary').click();
    const notes = panes.nth(2).locator('[data-file-entry-name="notes.md"]');
    const selectedNotes = notes.and(page.locator('[aria-selected="true"]'));
    await notes.click();
    await selectedNotes.waitFor();
    assert.equal(await panes.nth(2).locator('[aria-selected="true"]').count(), 1);
    await setDestinationPane(page, await panes.nth(3).getAttribute('data-pane-id'));
    await page.getByRole('combobox', { name: 'Transfer destination pane', exact: true })
        .locator('option:checked').filter({ hasText: /^Pane 4: C:\/Pane4$/ }).waitFor({ state: 'attached' });
    await page.getByRole('button', { name: 'Copy to other pane', exact: true }).click();
    // The preceding paste also shows 1/1. Wait for this copy and its source
    // selection reset before selecting the file we expect to survive resizing.
    await page.waitForFunction(async () => {
        const { useFileManagementStore } = await import('/src/views/fileLibrary/management/fileManagementStore.ts');
        const { results, transferRunning } = useFileManagementStore.getState();
        return !transferRunning && results.length === 1 && results[0].operation_type === 'copy'
            && results[0].status === 'success' && results[0].path_after === 'C:/Pane4/notes.md';
    });
    await page.getByText('Operation results · 1/1', { exact: true }).first().waitFor();
    await notes.and(page.locator('[aria-selected="false"]')).click();
    await selectedNotes.waitFor();
    await page.screenshot({ path: path.join(output, 'four-pane.png') });
    assert.equal(await page.locator('.wb-layout[data-rows="2"]').count(), 1);
    await page.getByRole('separator', { name: 'Resize panes 1', exact: true }).first().focus();
    await page.keyboard.press('ArrowRight');
    contextMenu = await openContextMenuForPane(page, panes.nth(0), 'Document-000.md');
    await focusPane(page, 3);
    await page.waitForFunction(() => !document.querySelector('[data-context-menu]'));
    contextMenu = await openContextMenuForPane(page, panes.nth(0), 'Document-000.md');
    await page.getByRole('button', { name: 'New tab', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('[data-context-menu]'));
    await setPaneCount(page, 1);
    await navigatePane(page, panes.nth(0), 'C:/U3/Right');
    const tabs = page.locator('.wb-tabs').getByRole('tab');
    await tabs.nth(1).focus();
    // The first tab owns four panes and the second owns one. A restored tab
    // must not start at zero opacity just because its column count differs.
    await page.evaluate(() => {
        window.paneOpacityDrops = [];
        const sample = () => {
            for (const pane of document.querySelectorAll('[role="tabpanel"]:not([hidden]) [data-pane-id]:not([hidden])')) {
                if (pane.getClientRects().length && Number(getComputedStyle(pane).opacity) < 1) {
                    window.paneOpacityDrops.push(pane.dataset.paneId);
                }
            }
            window.paneFrame = requestAnimationFrame(sample);
        };
        sample();
    });
    for (const [key, index] of [['Control+Shift+Tab', 0], ['Control+Tab', 1], ['Control+t', 2], ['Control+w', 1]]) {
        await page.keyboard.press(key);
        await tabs.nth(index).and(page.locator('[aria-selected="true"]:focus')).waitFor();
    }
    assert.equal(await tabs.count(), 2);
    await tabs.first().click();
    assert.deepEqual(await page.evaluate(() => {
        cancelAnimationFrame(window.paneFrame);
        return [...new Set(window.paneOpacityDrops)];
    }), [], 'switching between one and four panes must not fade the visible panes');
    await setPaneCount(page, 1);
    await tabs.nth(1).click();
    const activeTabPanel = page.locator('[role="tabpanel"]:not([hidden])');
    await activeTabPanel.locator('[data-file-library-status-host] [data-file-library-status]').waitFor();
    assert.equal(await activeTabPanel.locator('[data-file-library-status-host] [data-file-library-status]').count(), 1);
    await assertPortalOwnership(page);
    await tabs.first().click();
    await setPaneCount(page, 4);
    await page.locator('.wb-tabs').getByRole('tab').first().click();
    assert.equal(await readPaneCount(page), '4');
    await assertPortalOwnership(page);
    await page.setViewportSize({ width: 800, height: 800 });
    await page.locator('.wb-multi-toolbar.is-narrow-switcher').waitFor();
    assert.equal(await page.locator('[data-pane-id]:visible').count(), 1);
    await focusPane(page, 3);
    const narrowSwitcher = page.locator('.wb-multi-toolbar.is-narrow-switcher');
    const paneTabs = narrowSwitcher.getByRole('tab');
    await narrowSwitcher.waitFor();
    assert.equal(await paneTabs.count(), 4);
    await paneTabs.nth(3).focus();
    for (const [key, index] of [['Home', 0], ['ArrowLeft', 3], ['ArrowRight', 0], ['End', 3]]) {
      await page.keyboard.press(key);
      await paneTabs.nth(index).and(narrowSwitcher.locator('[aria-selected="true"]')).waitFor();
      assert.equal(await paneTabs.nth(index).evaluate(el => el === document.activeElement), true);
      assert.equal(await narrowSwitcher.locator('[role="tab"][tabindex="0"]').count(), 1);
      assert.equal(await panes.nth(index).getAttribute('data-focused'), 'true');
    }
    await paneTabs.nth(1).click();
    await paneTabs.nth(1).and(narrowSwitcher.locator('[aria-selected="true"]')).waitFor();
    await paneTabs.nth(2).click();
    await paneTabs.nth(2).and(narrowSwitcher.locator('[aria-selected="true"]')).waitFor();
    assert.equal(await narrowSwitcher.locator('[data-wb-multi-bar-slot]').count(), 0);
    assert.equal(await page.locator('[data-pane-id]:visible').count(), 1);
    assert.equal(await page.locator('[data-pane-id][data-focused="true"]:visible').count(), 1);
    await assertPortalOwnership(page);
    await selectedNotes.waitFor();
    await page.screenshot({ path: path.join(output, 'compact-pane.png') });
    await page.setViewportSize({ width: 1800, height: 1100 });
    await narrowSwitcher.waitFor({ state: 'hidden' });
    assert.equal(await page.locator('[data-pane-id]:visible').count(), 4);
    await selectedNotes.waitFor();
    assert.equal(await panes.nth(2).locator('[aria-selected="true"]').count(), 1);
    await page.reload();
    await page.locator('[data-workbench-ready="true"]').waitFor();
    assert.equal(await readPaneCount(page), '4');
    assert.equal(await page.locator('.wb-tabs').getByRole('tab').count(), 2);
    await assertPortalOwnership(page);
    await panes.first().locator(".wb-subpane-head").click();
    await sharedToolbar.locator('[data-file-library-query-menu] > summary').click();
    assert.equal(await sharedToolbar.locator('[data-browse-sort]').inputValue(), 'size');
    await panes.first().locator('[title="C:/U3/Left"]').first().waitFor();
    await page.waitForTimeout(300);
    assert.equal(await page.locator('[data-pane-id]:visible').count(), 4);
    // A real legacy stored session keeps its hidden second pane through migration.
    const legacy = await page.evaluate(() => {
        const saved = JSON.parse(localStorage.getItem('fylura:file-library-workbench:v1'));
        const tab = saved.tabs[0];
        return { version: 1, activeTabIndex: 0,
            tabs: [{ id: tab.id, panes: tab.panes.slice(0, 2), activePaneIndex: 0, dual: false }],
        };
    });
    await page.addInitScript((saved) => {
        localStorage.removeItem('fylura:file-library-workbench:v1');
        localStorage.setItem('zen-canvas:file-library-workbench:v1', JSON.stringify(saved));
    }, legacy);
    await page.reload();
    await page.locator('[data-workbench-ready="true"]').waitFor();
    assert.equal(await readPaneCount(page), '1');
    await setPaneCount(page, 2);
    await panes.nth(1).locator('[title="C:/U3/Right"]').first().waitFor();
    console.log(JSON.stringify({ ok: true, output, checks: ['context menus in one/two/three/four panes', 'right-click pane activation', 'rename/copy/cut/paste target ownership', 'pane/tab switch dismissal', 'four independent navigation paths', 'pane-local sorting', 'smart filter switching, isolation and clearing', 'explicit pane 3→4 copy', 'separator keyboard resize', 'per-tab count', 'active single-pane tab owns its status portal', 'focused pane More slot and single tab CTA portal ownership', 'compact selection retention', 'restart paths/sort/splits', 'legacy single with hidden second pane'], errors }));
    assert.deepEqual(errors, []);
}
catch (e) {
    await page.screenshot({ path: path.join(output, 'failure.png') });
    console.log((await page.locator('body').innerText()).slice(0, 2500));
    throw e;
}
finally {
    await browser.close();
    await server.close();
}
