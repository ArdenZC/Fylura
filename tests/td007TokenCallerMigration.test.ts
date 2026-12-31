import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const targetFiles = {
  inspector: "src/views/fileLibrary/context/FileLibraryInspector.tsx",
  previewFileRow: "src/views/timeline/PreviewFileRow.tsx",
  timeline: "src/views/timeline/TimelineView.tsx"
} as const;

const targetedAliases = [
  "--surface-soft",
  "--ink",
  "--muted",
  "--quiet",
  "--line",
  "--zc-focus-ring",
  "--zc-focus-ring-soft"
] as const;

function read(path: string): string {
  return readFileSync(resolve(path), "utf8");
}

describe("TD-007-P1 bounded token caller migration", () => {
  it("leaves every named file caller-zero for the targeted aliases", () => {
    for (const path of Object.values(targetFiles)) {
      const source = read(path);
      for (const alias of targetedAliases) {
        expect(source, `${path} still uses ${alias}`).not.toContain(`var(${alias})`);
      }
    }
  });

  it("uses the existing semantic roles for each migrated presentation concern", () => {
    const inspector = read(targetFiles.inspector);
    const previewFileRow = read(targetFiles.previewFileRow);
    const timeline = read(targetFiles.timeline);

    expect(inspector).toContain("var(--zc-surface-subtle)");
    expect(inspector).toContain("var(--zc-text-primary)");
    expect(inspector).toContain("var(--zc-text-secondary)");
    expect(inspector).toContain("var(--zc-text-tertiary)");
    expect(inspector).toContain("var(--zc-divider)");

    expect(previewFileRow).toContain("var(--zc-text-secondary)");
    expect(previewFileRow).toContain("var(--zc-text-tertiary)");
    expect(previewFileRow).toContain("riskLabel");
    expect(previewFileRow).toContain("../fileLibrary/presentation/fileLibraryPresentation");

    expect(timeline).toContain("var(--zc-text-secondary)");
    expect(timeline).toContain("var(--zc-divider)");
    expect(timeline).toContain("focusVisibleState");
  });

  it("keeps selection, focus and operation authority boundaries intact", () => {
    const inspector = read(targetFiles.inspector);
    const previewFileRow = read(targetFiles.previewFileRow);
    const timeline = read(targetFiles.timeline);
    expect(read("src/views/fileLibrary/list/SharedFileList.tsx")).toContain("aria-selected={selected}");
    expect(inspector).toContain("selectedSurface");
    expect(inspector).not.toContain("border-[var(--zc-primary)] bg-[var(--zc-surface-selected)]");
    expect(inspector).toContain("focusVisibleState");
    expect(previewFileRow).toContain("resolvePreviewEligibility");
    expect(previewFileRow).toContain("riskLabel(preview.risk_level, t)");
    expect(timeline).not.toContain("useFileLibraryStore");
    expect(timeline).toContain("previewScope");
    expect(timeline).toContain("useOperationQueueStore");
    expect(timeline).toContain("executeSelected(true)");
  });
});
