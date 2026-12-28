import { ChevronRight } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { useCommandContext, useI18nContext } from "../../../contexts/AppContexts";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import type { FileLibraryPathCrumb } from "../pathSemantics";
import type { BrowseSourceOwner } from "./browseSourceOwner";

export function BrowseCrumbStrip({ source, segments, editable }: {
  source: Pick<BrowseSourceOwner, "breadcrumbs" | "navigateToBreadcrumb" | "openKnownLocation">;
  segments: readonly FileLibraryPathCrumb[] | null;
  editable: boolean;
}) {
  const { t, language } = useI18nContext();
  const { platform } = useCommandContext();
  const strip = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const node = strip.current;
    if (!node) return;
    const measure = () => {
      if (node.clientWidth) setWidth(node.clientWidth);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const crumbs = segments ?? source.breadcrumbs;
  function labelAt(index: number) {
    const { label } = crumbs[index];
    if (!segments && index === 0 && label === "Finder") {
      return platform === "darwin" ? "Macintosh HD" : language === "en" ? "This PC" : "本机";
    }
    return label;
  }
  // Reserve the current name first. Budget for separators and wide glyphs
  // without laying out a hidden copy of a potentially very deep path.
  let hidden = Math.max(0, crumbs.length - 1);
  let available = width;
  for (let i = crumbs.length - 1; i >= 0; i--) {
    const label = labelAt(i);
    const size = Math.min(204, 10 + (i ? 14 : 0) + label.length * 8 + (label.match(/[^\x00-\x7f]/g)?.length ?? 0) * 6);
    if (i < crumbs.length - 1 && size + (i ? 28 : 0) > available) break;
    available -= size;
    hidden = i;
  }
  function navigate(index: number) {
    if (index < 0 || index >= crumbs.length - 1) return;
    // Only the suffix belongs to the session. Earlier ancestors must go
    // through ordinary Browse admission, including when chosen in the menu.
    const admitted = source.breadcrumbs.at(index - crumbs.length);
    if (admitted) source.navigateToBreadcrumb(admitted);
    else if (segments) void source.openKnownLocation(segments[index].path, segments[index].label);
  }
  return (
    <div ref={strip} className="browse-crumb-strip">
      {hidden > 0 && (
        <select className="browse-crumb-overflow" value="" aria-label={t("browseBreadcrumbLabel")}
          onChange={event => navigate(event.currentTarget.selectedIndex - 1)}>
          <option value="" disabled>…</option>
          {crumbs.slice(0, hidden).map((_, index) => (
            <option key={index} value={index}>{segments ? displayPathWithoutNamespace(segments[index].path) : labelAt(index)}</option>
          ))}
        </select>
      )}
      {crumbs.length === 0 && <span className="browse-breadcrumb" aria-current="page">{t("browseCurrentFolder")}</span>}
      {crumbs.slice(hidden).map((crumb, offset) => {
        const index = hidden + offset;
        const current = index === crumbs.length - 1;
        return (
          <span className="inline-flex min-w-0 items-center" key={"path" in crumb ? crumb.path : JSON.stringify([crumb.sessionId, crumb.pathRef.id])}>
            {index > 0 && <ChevronRight className="browse-breadcrumb-separator" size={14} aria-hidden="true" />}
            <button className="browse-breadcrumb" type="button" disabled={current && !editable}
              aria-current={current ? "page" : undefined}
              title={"path" in crumb ? displayPathWithoutNamespace(crumb.path) : labelAt(index)}
              onClick={current ? undefined : () => navigate(index)}>
              {labelAt(index)}
            </button>
          </span>
        );
      })}
    </div>
  );
}
