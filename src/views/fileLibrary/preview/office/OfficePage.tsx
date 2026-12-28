import type { ReactNode } from "react";
import type { OfficeLayout } from "../../../../types/fileWorkspace";
export { OfficeAssets, type AssetSource } from "./parts";
import { WordDocument } from "./WordDocument";
import { Sheet } from "./Sheet";
import { Slide } from "./Slide";
import "./pages.css";

export function OfficePage({
  layout,
  index,
  format,
  lines,
  fallback,
}: {
  layout: OfficeLayout;
  index: number;
  format: string;
  lines: string[];
  fallback: ReactNode;
}) {
  const page = layout.pages[index];
  if (!page?.c?.length) return fallback;
  if (format === "docx") return <WordDocument page={page} styles={layout.styles} fallback={fallback} />;
  if (format === "xlsx") return <Sheet page={page} styles={layout.styles} lines={lines} fallback={fallback} />;
  return <Slide page={page} styles={layout.styles} fallback={fallback} />;
}
