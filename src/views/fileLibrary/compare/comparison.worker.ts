import { compareFolders, type Difference } from "./compareFolders";
import type { BrowsePresentationEntry } from "../presentation/contracts";

type Indexed = BrowsePresentationEntry & { index: number };
const sides: Indexed[][] = [[], []];
self.onmessage = ({ data }: MessageEvent<{ side: number; entries?: Indexed[]; modified: boolean }>) => {
  if (data.entries) {
    sides[data.side].push(...data.entries);
    self.postMessage("next");
    return;
  }
  const rows = compareFolders(sides[0], sides[1], data.modified);
  for (let i = 0; i < rows.length; i += 2048) {
    const page = rows.slice(i, i + 2048).map(({ left, right, status }): [number, number, Difference] =>
      [(left as Indexed | undefined)?.index ?? -1, (right as Indexed | undefined)?.index ?? -1, status]);
    self.postMessage(page);
  }
  self.postMessage("done");
};
