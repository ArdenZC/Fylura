// Browser font substitution can turn a one-line label into two lines or
// overflow a placeholder even with the document's saved fontScale. Measure
// the unscaled frame, not the zoomed preview window. Batch layout reads.
export function fitSlideText(slide: HTMLElement) {
  type Fit = { lines: HTMLElement[]; scale: number };
  const fits: Fit[] = [];
  const labels: { line: HTMLElement; width: number; fit: Fit }[] = [];
  for (const box of slide.querySelectorAll<HTMLElement>("[data-slide-fit]")) {
    const lines = Array.from(box.querySelectorAll<HTMLElement>(":scope > p"));
    if (!lines.length || !box.clientHeight) continue;
    const css = getComputedStyle(box);
    const height = box.clientHeight - parseFloat(css.paddingTop) - parseFloat(css.paddingBottom);
    const width = box.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight);
    if (!(height > 0 && width > 0)) continue;
    const last = lines[lines.length - 1];
    const used = last.offsetTop + last.offsetHeight - lines[0].offsetTop;
    const line = lines[0];
    if (used <= height + 2 && line.scrollWidth <= width + 2) continue;
    const auto = box.dataset.slideFit === "auto";
    const fit = { lines, scale: auto && used > height ? height / used : 1 };
    if (lines.length === 1 && !line.querySelector("br") && height < 1.65 * parseFloat(getComputedStyle(line).fontSize)) {
      labels.push({ line, width, fit });
    } else if (!auto) continue;
    fits.push(fit);
  }
  for (const { line } of labels) line.style.width = "max-content";
  for (const { line, width, fit } of labels) {
    const ratio = width / line.offsetWidth;
    if (ratio >= 0.65 && ratio < 1) fit.scale = ratio * 0.98;
  }
  for (const { line } of labels) line.style.removeProperty("width");
  for (const { lines, scale } of fits) {
    if (scale < 1) for (const line of lines) line.style.zoom = String(Math.max(0.65, scale));
  }
  return () => {
    for (const { lines } of fits) for (const line of lines) line.style.removeProperty("zoom");
  };
}
