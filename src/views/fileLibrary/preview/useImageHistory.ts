import { useState } from "react";
import { editLimit, type ImageEdit } from "./imageEdits";

// Snapshots share all unchanged commands and their points. Neither a bitmap
// nor a file reference is placed in history. A completed drag is one step.
interface Timeline {
  before: ImageEdit[][];
  edits: ImageEdit[];
  after: ImageEdit[][];
  group?: string;
}
export function useImageHistory(rotate: boolean) {
  const [state, set] = useState<Timeline>(() => ({
    before: rotate ? [[]] : [],
    edits: rotate ? [{ kind: "rotate" }] : [],
    after: [],
  }));
  const { before, edits, after } = state;
  function record(next: ImageEdit[], group?: string) {
    if (next.length > editLimit) return;
    set({
      edits: next,
      before: group && group === state.group ? before : [...before.slice(1 - editLimit), edits],
      after: [],
      group,
    });
  }
  function go(forward: boolean) {
    const target = (forward ? after : before).at(-1);
    if (!target) return;
    set({
      before: forward ? [...before, edits] : before.slice(0, -1),
      edits: target,
      after: forward ? after.slice(0, -1) : [...after, edits],
    });
  }
  function endGroup() {
    set((s) => (s.group ? { ...s, group: undefined } : s));
  }
  return { edits, record, go, canUndo: !!before.length, canRedo: !!after.length, endGroup };
}
