/** Browser fixture only. No native path access or filesystem operations. */
import { chromium } from "playwright";
import { createServer } from "vite";
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

const output = ".tmp-tests/named-workspaces";
await mkdir(output, { recursive: true });
const server = await createServer({ cacheDir: output + "/vite", server: { host: "127.0.0.1", port: 0, strictPort: false } });
await server.listen();
const browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH });
const page = await browser.newPage({ viewport: { width: 1500, height: 930 }, reducedMotion: "reduce" });
const errors = [];
page.on("console", msg => { if (msg.type() === "error") console.error(msg.text()); });
page.on("pageerror", error => errors.push(error.message));
const button = name => page.getByRole("button", { name, exact: true });
const click = name => button(name).click();
const menu = page.locator(".wb-pane-menu-trigger");
const ready = () => page.locator('[data-workbench-ready="true"]').waitFor();
async function manage() {
  await menu.click();
  await click("Workspaces");
  await page.getByRole("dialog").waitFor();
}
async function save(action, name) {
  await click(action);
  const input = page.getByRole("textbox", { name: "Workspace name" });
  await input.fill(name);
  await input.press("Enter");
  await button("Open workspace " + name).waitFor();
}
try {
  page.setDefaultTimeout(45000);
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "platform", { get: () => "Win32" });
    localStorage.setItem("zc-onboarding-complete", "true");
    if (!localStorage.getItem("zc-language")) localStorage.setItem("zc-language", "en");
    if (!localStorage.getItem("zc-theme")) localStorage.setItem("zc-theme", "light");
  });
  await page.goto(server.resolvedUrls.local[0] + "?browser-mock=1&u3-folder-move=1");
  await click("Files");
  await ready();
  await click("Edit path (Ctrl/Cmd+L)");
  const path = page.getByRole("textbox", { name: "Folder path" });
  await path.fill("C:/U3/Left");
  await path.press("Enter");
  await page.locator("[data-file-entry-name]").first().waitFor();
  await manage();
  await save("Save current layout", "Research");
  await save("Duplicate Research", "Prep");
  await save("Rename Prep", "Teaching");
  await click("Close");
  await page.waitForFunction(() => document.activeElement?.classList.contains("wb-pane-menu-trigger"));
  await menu.click();
  await click("Pane × 4");
  await manage();
  await save("Save current layout", "Development");
  await page.screenshot({ path: output + "/workspaces.png" });
  await click("Open workspace Research");
  await ready();
  assert.equal(await menu.getAttribute("data-pane-count"), "1");
  await page.locator("[data-file-entry-name]").first().waitFor();
  await manage();
  await click("Delete preset Teaching");
  await click("Delete preset");
  assert.equal(await button("Open workspace Teaching").count(), 0);
  await click("Open workspace Development");
  await ready();
  assert.equal(await menu.getAttribute("data-pane-count"), "4");
  await page.reload();
  if (!await menu.isVisible()) await click("Files");
  await ready();
  assert.equal(await menu.getAttribute("data-pane-count"), "4");
  await page.evaluate(async () => {
    const { fileWorkspaceApi } = await import("/src/api/fileWorkspaceApi.ts");
    fileWorkspaceApi.browseRestore = async () => { throw new Error("offline"); };
  });
  await manage();
  await click("Open workspace Research");
  await ready();
  await button("Retry folder").waitFor();
  await page.screenshot({ path: output + "/offline.png" });
  await click("Retry folder");
  await page.locator("[data-file-entry-name]").first().waitFor();
  await page.evaluate(() => {
    localStorage.setItem("zc-language", "zh");
    localStorage.setItem("zc-theme", "dark");
  });
  await page.setViewportSize({ width: 900, height: 700 });
  await page.reload();
  if (!await menu.isVisible()) await click("文件");
  await ready();
  await menu.click();
  await click("命名工作区");
  await button("打开工作区 Development").waitFor();
  await page.screenshot({ path: output + "/narrow.png" });
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.deepEqual(errors, []);
  console.log("Named workspaces browser checks passed");
} catch (error) {
  console.error(errors, (await page.locator("body").innerText()).slice(-550));
  await page.screenshot({ path: output + "/error.png" });
  throw error;
} finally {
  await browser.close();
  await server.close();
}
