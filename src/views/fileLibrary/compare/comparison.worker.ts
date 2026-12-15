import { pairNames } from "./compareFolders";

// The worker only sees display names. Numeric pairs refer to immutable, generation-local pane rows.
const sides: string[][] = [[], []];
self.onmessage = ({ data }: MessageEvent<{ side: number; names?: string[] }>) => {
  if (data.names) {
    sides[data.side].push(...data.names);
    self.postMessage("next");
    return;
  }
  let page = new Int32Array(40 * 3), used = 0;
  function flush() {
    self.postMessage(page.subarray(0, used), { transfer: [page.buffer] });
    page = new Int32Array(1024 * 3);
    used = 0;
  }
  for (const pair of pairNames(sides[0], sides[1])) {
    if (!pair) continue;
    page[used++] = pair[0];
    page[used++] = pair[1];
    page[used++] = Number(pair[2]);
    if (used === page.length) flush();
  }
  if (used) flush();
  self.postMessage("done");
};
