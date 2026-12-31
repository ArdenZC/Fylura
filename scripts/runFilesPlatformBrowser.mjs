import assert from "node:assert/strict";
import { chromium, webkit } from "playwright";
import { createServer } from "vite";

const server = await createServer({ server: { port: 5347, strictPort: false, host: "127.0.0.1" }, optimizeDeps: {entries:["index.html"]}, logLevel: "error" });
await server.listen();
try {
  for (const [engine, platform, width] of [[webkit, "MacIntel", 1024], [chromium, "Win32", 1280]]) {
    const browser = await engine.launch();
    try {
      const page = await browser.newPage({ viewport: { width, height: 720 }, deviceScaleFactor: 2 });
      page.setDefaultTimeout(12000);
      const errors = [];
      page.on("pageerror", error => errors.push(error.message));
      await page.addInitScript(platform => {
        Object.defineProperty(navigator, "platform", { get: () => platform });
        localStorage.setItem("zc-onboarding-complete", "true");
        localStorage.setItem("zc-language", "zh");
        localStorage.setItem("zc-appearance-v1", JSON.stringify({style:"liquid"}));
      }, platform);
      await page.goto(server.resolvedUrls.local[0] + "?browser-mock=1&finder-fixture=1", { timeout: 60000, waitUntil:"domcontentloaded" });
      await page.locator("[data-nav-target=library]").click({timeout:30000});
      await page.getByRole("button", {name:"桌面 可用", exact:true}).click();
      const row = page.getByRole("option", { name: "notes.md, 文件", exact: true });
      await row.click();
      const mac = platform === "MacIntel";
      assert.equal(await page.evaluate(() => document.documentElement.lang), "zh-CN");
      assert.equal(await page.evaluate(() => window.devicePixelRatio), 2);
      const workbench = page.locator("[data-workbench]").first();
      assert.equal(await workbench.getAttribute("data-platform"), mac ? "darwin" : "win32");
      assert(await page.locator("#zc-main-sidebar .zc-sidebar-nav").first().evaluate(node => {
        const style = getComputedStyle(node);
        return (style.backdropFilter || style.webkitBackdropFilter || "").includes("blur(")
          || getComputedStyle(node.closest("#zc-main-sidebar")).backdropFilter?.includes("blur(");
      }));
      if (mac) {
        assert(await row.evaluate(el => el === document.activeElement));
        await page.keyboard.press("ArrowDown");
        await page.locator('[role=option][title="images-folder"]:focus').waitFor();
      }
      await page.locator('[data-file-library-view=list]').click();
      await row.click();
      const list = page.locator("[data-browse-list]");
      await list.focus();
      await page.keyboard.press(mac ? "Meta+c" : "Control+c");
      await page.getByText(/已准备复制 1 项/).waitFor();
      const folder = page.getByRole("option", {name:"mock-folder, 文件夹", exact:true});
      const toggle = async (entry, selected) => {
        await entry.locator("[data-row-select-toggle]").click();
        assert.equal(await entry.getAttribute("aria-selected"), String(selected));
      };
      const checkBackgroundClick = async (surface, entry, target) => {
        await entry.locator(target).click();
        assert.equal(await entry.getAttribute("aria-selected"), "true");
        const blank = await surface.evaluate(node => {
          const bounds = node.getBoundingClientRect();
          for (let y = bounds.bottom - 16; y > bounds.top + 50; y -= 15) {
            const x = bounds.left + node.clientWidth / 2;
            const hit = document.elementFromPoint(x, y);
            if (node.contains(hit) && !hit.closest("[role=gridcell],[role=option],button,input,a")) return { x, y };
          }
        });
        assert(blank, "expected blank space below the folder");
        await page.keyboard.down("Shift");
        await page.mouse.click(blank.x, blank.y);
        await page.keyboard.up("Shift");
        assert.equal(await entry.getAttribute("aria-selected"), "true", "modified background click preserves selection");
        await page.mouse.click(blank.x, blank.y);
        assert.equal(await entry.getAttribute("aria-selected"), "false", "background click clears selection");
        assert.equal(await surface.locator('[aria-selected="true"]').count(), 0);
        assert.equal(await page.locator(".fm-inline-rename").count(), 0);
      };
      await toggle(folder, true);
      assert.equal(await row.getAttribute("aria-selected"), "true", "checking a folder keeps other selections");
      await toggle(folder, false);
      await folder.locator(".shared-file-list-icon").click();
      assert.equal(await folder.getAttribute("aria-selected"), "true");
      assert.equal(await row.getAttribute("aria-selected"), "false", "a plain click selects only the folder");
      assert.equal(await folder.locator(".shared-file-list-checkbox svg").count(), 0);
      await checkBackgroundClick(list, folder, ".shared-file-list-icon");
      await folder.locator(".shared-file-list-icon").click();
      await list.focus();
      await page.keyboard.press(mac ? "Meta+ArrowDown" : "Enter");
      const atPath = async path => {
        await page.locator(`.wb-pathbar[title="${path}"]:visible`).first().waitFor();
      };
      const desktop = "/mock/home/Desktop";
      const openFolder = async (entry, target) => {
        const body = entry.locator(target);
        await body.click();
        await atPath(desktop);
        assert.equal(await entry.getAttribute("aria-selected"), "true");
        assert.equal(await entry.locator(".shared-file-list-checkbox").getAttribute("data-checked"), "false");
        assert(await entry.evaluate(el => el.classList.contains("is-focused") && el.classList.contains("is-selected")));
        await page.waitForTimeout(550);
        await body.click();
        const input = page.locator(".fm-inline-rename");
        await input.waitFor();
        assert.equal(await input.inputValue(), "mock-folder");
        assert.deepEqual(await input.evaluate(el => [el.selectionStart, el.selectionEnd]), [0, 11]);
        await input.press("Escape");
        await input.waitFor({ state: "detached" });
        await body.dblclick();
      };
      await atPath(desktop + "/mock-folder");
      await page.locator('.wb-pathbar:visible button[title="后退"]:enabled').first().waitFor();
      await page.keyboard.press(mac ? "Meta+[" : "Alt+ArrowLeft");
      await atPath(desktop);
      await page.locator('.wb-pathbar:visible button[title="前进"]:enabled').first().waitFor();
      await page.keyboard.press(mac ? "Meta+]" : "Alt+ArrowRight");
      await atPath(desktop + "/mock-folder");
      if (mac) {
        await page.locator('[data-file-library-view=list]').click();
        await list.hover();
        await page.mouse.wheel(-145, 0);
        await atPath(desktop);
        await page.locator('.wb-pathbar:visible button[title="前进"]:enabled').first().waitFor();
        await page.keyboard.press("Meta+]");
        await atPath(desktop + "/mock-folder");
        await page.locator('[data-file-library-view=columns]').click();
        const columns = page.locator(".browse-columns");
        // Constrain this pane like a narrow split view.
        await columns.evaluate(el => { el.style.maxWidth = "260px"; });
        await page.locator('.browse-column-list[role=listbox]').hover();
        await columns.evaluate(el => { el.scrollLeft = el.scrollWidth; });
        const right = await columns.evaluate(el => el.scrollLeft);
        assert(right > 45);
        await page.mouse.wheel(-45, 0);
        await page.waitForFunction(x => document.querySelector(".browse-columns").scrollLeft < x, right);
      }
      await page.locator('[data-file-library-view=grid]').click();
      const grid = page.locator("[data-browse-grid]");
      await grid.focus();
      await page.keyboard.press(mac ? "Meta+ArrowUp" : "Alt+ArrowUp");
      await atPath(desktop);
      // Each location can restore a different view. Folder cells may also
      // include a thumbnail status in their accessible name.
      await page.locator('[data-file-library-view=grid]').click();
      const tile = grid.getByRole("gridcell", {name:/^mock-folder, 文件夹/});
      await toggle(tile, true);
      await toggle(tile, false);
      await checkBackgroundClick(grid, tile, ".shared-file-grid-name");
      await openFolder(tile, ".shared-file-grid-name");
      await atPath(desktop + "/mock-folder");
      await page.keyboard.press(mac ? "Meta+[" : "Alt+ArrowLeft");
      await atPath(desktop);
      if (mac) {
        await page.locator('[data-file-library-view=columns]').click();
        const current = page.locator('[data-browse-column-current] [title="mock-folder"][role=option]');
        await toggle(current, true);
        await toggle(current, false);
        await checkBackgroundClick(page.locator("[data-browse-column-current]"), current, ".browse-column-name");
        await openFolder(current, ".browse-column-name");
        await atPath(desktop + "/mock-folder");
        await page.keyboard.press("Meta+[");
        await atPath(desktop);
      }
      await page.locator('[data-file-library-view=list]').click();
      await openFolder(folder, "[data-entry-name]");
      await atPath(desktop + "/mock-folder");
      await page.keyboard.press(mac ? "Meta+[" : "Alt+ArrowLeft");
      await atPath(desktop);
      await page.keyboard.press(mac ? "Meta+l" : "Control+l");
      const input = page.locator(".wb-pathbar:visible input");
      await input.fill("test directory");
      assert(await input.evaluate(node => node.dispatchEvent(new KeyboardEvent("keydown", {
        bubbles: true, cancelable: true, altKey: true, key: "ArrowLeft"
      }))), "word navigation belongs to the editor");
      assert.equal(await input.inputValue(), "test directory");
      await input.fill("C:/U3/Finder/Documents/Workspace");
      await input.press("Enter");
      await input.waitFor({state:"hidden"});
      await page.locator('[data-file-library-view=list]').click();
      const project = page.getByRole("option", {name:/project-notes/});
      await project.click();
      await list.focus();
      // This fixture only mutates the in-memory browser filesystem.
      assert.equal(await page.evaluate(() => "__TAURI_INTERNALS__" in window), false);
      const ignored = await list.evaluate((node, mac) => node.dispatchEvent(new KeyboardEvent("keydown", {
        bubbles: true, cancelable: true, shiftKey: true, metaKey: mac, key: mac ? "Backspace" : "Delete"
      })), mac);
      assert(ignored, "modified delete must not start a transfer");
      assert.equal(await project.getAttribute("aria-selected"), "true");
      await page.keyboard.press(mac ? "Meta+Backspace" : "Delete");
      await page.getByText(/本次操作已结束/).waitFor();
      await atPath("C:/U3/Finder/Documents/Workspace");
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
      await page.setViewportSize({ width: 580, height: 640 });
      await page.locator("[data-nav-target=settings]").click();
      const nav = page.locator("[data-settings-section-nav]");
      await nav.waitFor();
      const manager = page.locator('[data-settings-search-label="Windows 默认文件管理器"]');
      if (mac) {
        assert.equal(await manager.count(), 0);
      } else {
        await manager.waitFor();
        assert.equal(await manager.locator("button").count(), 0, "browser mocks cannot enable system integration");
        assert(await manager.evaluate(row => row.scrollWidth <= row.clientWidth + 1));
      }
      assert(await nav.evaluate(el => el.scrollWidth - el.clientWidth >= 60));
      await nav.hover();
      await page.mouse.wheel(30, 0);
      await page.waitForFunction(() => document.querySelector("[data-settings-section-nav]").scrollLeft === 30);
      // At 2x, the engines report different CSS deltas for the same physical wheel input.
      await nav.evaluate(el => {
        el.addEventListener("wheel", event => { el.dataset.wheel = JSON.stringify({
          delta: event.deltaY, consumed: event.defaultPrevented, left: el.scrollLeft
        }); }, { once: true });
      });
      await page.mouse.wheel(0, 30);
      await page.waitForFunction(() => document.querySelector("[data-settings-section-nav]").dataset.wheel);
      const { delta, consumed, left } = await nav.evaluate(el => JSON.parse(el.dataset.wheel));
      assert(consumed && delta > 0);
      assert.equal(left, 30 + delta);
      // The slider controls panel paint, not descendants or the native window.
      await page.locator("#settings-wallpaper > summary").click();
      const clarity = page.locator('#settings-wallpaper input[aria-label="玻璃通透度"]');
      await clarity.press("End");
      await page.locator("html[data-clear-glass]").waitFor();
      assert.equal(await clarity.inputValue(), "100");
      assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem("zc-appearance-v1")).clarity), 100);
      await page.waitForFunction(() => [".zc-titlebar", ".zc-app-workspace", ".settings-v340-group-rows"].every(selector => {
        const node = document.querySelector(selector);
        if (!node) return false;
        const css = getComputedStyle(node);
        return css.opacity === "1" && css.backgroundColor === "rgba(0, 0, 0, 0)" &&
          css.backgroundImage === "none" && (css.backdropFilter || css.webkitBackdropFilter) === "none";
      }));
      await page.locator(".appearance-layer [data-wallpaper]").waitFor();
      assert.equal(await clarity.evaluate(el => getComputedStyle(el).opacity), "1");
      await clarity.press("ArrowLeft");
      await page.locator("html:not([data-clear-glass])").waitFor();
      assert.equal(await clarity.inputValue(), "99");
      await page.waitForFunction(() => getComputedStyle(document.querySelector(".zc-app-workspace")).backgroundColor !== "rgba(0, 0, 0, 0)");
      if (mac) {
        await page.setViewportSize({ width: 820, height: 640 });
        const controls = page.locator('.zc-app-frame[data-platform="macos"] .zc-mac-controls');
        const buttons = controls.locator("button");
        assert.equal(await buttons.count(), 3);
        await buttons.first().hover();
        assert(await buttons.evaluateAll(items => items.every(button => {
          const box = button.getBoundingClientRect();
          return box.width >= 22 && box.height >= 22 && button.ariaLabel &&
            getComputedStyle(button.querySelector("svg")).opacity === "1";
        })));
        assert(await page.locator(".zc-titlebar").evaluate(el => el.scrollWidth <= el.clientWidth));
        await page.mouse.move(400, 300);
        await buttons.last().focus();
        assert.equal(await buttons.last().locator("svg").evaluate(el => getComputedStyle(el).opacity), "1");
        await page.evaluate(() => {
          const key = "zc-appearance-v1";
          localStorage.setItem(key, JSON.stringify({ style: "liquid", clarity: 100, reduceTransparency: true }));
          window.dispatchEvent(new StorageEvent("storage", { key }));
        });
        await page.locator("html[data-solid-glass]").waitFor();
        assert.equal(await page.locator("html[data-clear-glass]").count(), 0);
        assert.equal(await page.locator(".zc-titlebar").evaluate(el => {
          const style = getComputedStyle(el);
          return style.backdropFilter || style.webkitBackdropFilter;
        }), "none");
        await page.goto(server.resolvedUrls.local[0] + "?mode=search&browser-mock=1");
        await page.locator("html[lang=zh-CN] input").first().waitFor();
        assert(await page.evaluate(() => getComputedStyle(document.documentElement).fontFamily.includes("PingFang SC")));
      }
      assert.deepEqual(errors, []);
      console.log(engine.name(), platform, "file shortcuts passed");
    } finally {
      await browser.close();
    }
  }
} finally {
  await server.close();
}
