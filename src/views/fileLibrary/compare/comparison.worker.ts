import { pairNames } from "./compareFolders";

// The worker only sees display names. Numeric pairs refer to immutable, generation-local pane rows.
const sides: string[][] = [[], []];
let output: Generator<Int32Array> | undefined;
self.onmessage = ({ data }: MessageEvent<{ side: number; names?: string[] }>) => {
  if (data.names) {
    sides[data.side].push(...data.names);
    self.postMessage("next");
    return;
  }
  // Limit outstanding result pages when the UI thread is busy.
  output ??= pages();
  for (let i = 0; i < 4; i++) {
    const item = output.next();
    if (item.done) { self.postMessage("done"); return; }
    self.postMessage(item.value, { transfer: [item.value.buffer] });
  }
  self.postMessage("more");
};

function* pages() {
  let page = new Int32Array(40 * 3), used = 0;
  for (const pair of pairNames(sides[0], sides[1])) {
    if (!pair) continue;
    page[used++] = pair[0];
    page[used++] = pair[1];
    page[used++] = Number(pair[2]);
    if (used === page.length) {
      yield page;
      page = new Int32Array(1024 * 3);
      used = 0;
    }
  }
  if (used) yield page.subarray(0, used);
}
