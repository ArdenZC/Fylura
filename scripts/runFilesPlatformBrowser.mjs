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
      await folder.click();
      await list.focus();
      await page.keyboard.press(mac ? "Meta+ArrowDown" : "Enter");
      const atPath = async path => {
        await page.locator(`.wb-pathbar[title="${path}"]:visible`).first().waitFor();
      };
      const desktop = "/mock/home/Desktop";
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
          localStorage.setItem(key, JSON.stringify({ style: "liquid", reduceTransparency: true }));
          window.dispatchEvent(new StorageEvent("storage", { key }));
        });
        await page.locator("html[data-solid-glass]").waitFor();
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
