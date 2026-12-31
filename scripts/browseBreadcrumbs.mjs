const currentFolder = '[data-browse-breadcrumbs] button.browse-breadcrumb[aria-current="page"]';

export function waitForBrowseFolder(page, name) {
  return page.locator(currentFolder).and(page.getByText(name, { exact: true })).waitFor({ state: "visible" });
}

// These fixtures navigate one level below a known folder. A narrow strip moves
// ancestors into the native selector, leaving only the current folder as a button.
export async function captureBrowseParent(page) {
  const current = page.locator(currentFolder);
  const name = await current.innerText();
  const path = await current.getAttribute("title") || name;
  return async function returnToParent() {
    const strip = page.locator("[data-browse-breadcrumbs]");
    const parent = strip.locator('button.browse-breadcrumb:not([aria-current="page"])')
      .and(page.getByText(name, { exact: true }));
    if (await parent.isVisible()) {
      await parent.click();
    } else {
      await strip.locator("select.browse-crumb-overflow").selectOption({ label: path });
    }
    await waitForBrowseFolder(page, name);
  };
}
