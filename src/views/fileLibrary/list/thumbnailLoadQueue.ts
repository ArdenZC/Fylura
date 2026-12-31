// One queue per WebView, shared by every mounted Grid and Inspector. Keep a
// small amount of work ahead of the two backend thumbnail workers.
export const MAX_CONCURRENT_THUMBNAIL_REQUESTS = 4;
const rank = { overscan: 0, visible: 1, inspector: 2 };
export type ThumbnailPriority = keyof typeof rank;

interface ThumbnailLoad {
  paneId: string | undefined;
  priority: () => ThumbnailPriority;
  run: () => Promise<void>;
}

const panes = new Map<string | undefined, Set<ThumbnailLoad>>();
let running = 0;
let scheduled = false;

function takeNext() {
  let best: ThumbnailLoad | undefined;
  let highest = -1;
  for (const queue of panes.values()) {
    for (const load of queue) {
      const priority = rank[load.priority()];
      if (priority > highest) {
        best = load;
        highest = priority;
      }
    }
  }
  if (!best) return;
  // Round-robin panes at equal priority, preserving FIFO within each pane.
  const queue = panes.get(best.paneId)!;
  queue.delete(best);
  panes.delete(best.paneId);
  if (queue.size) panes.set(best.paneId, queue);
  return best;
}

function dispatch() {
  scheduled = false;
  while (running < MAX_CONCURRENT_THUMBNAIL_REQUESTS) {
    const next = takeNext();
    if (!next) break;
    running++;
    // Cancelled IPC still occupies a slot until its actual promise settles.
    void next.run().finally(() => {
      running--;
      dispatch();
    });
  }
}

/** Only mounted cells wait here. Batch one React commit before choosing work. */
export function enqueueThumbnailLoad(load: ThumbnailLoad) {
  const queue = panes.get(load.paneId) ?? new Set<ThumbnailLoad>();
  panes.set(load.paneId, queue);
  queue.add(load);
  if (!scheduled && running < MAX_CONCURRENT_THUMBNAIL_REQUESTS) {
    scheduled = true;
    queueMicrotask(dispatch);
  }
  return () => {
    if (queue.delete(load) && !queue.size) panes.delete(load.paneId);
  };
}
