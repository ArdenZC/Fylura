import { fileManagementApi as api, type TreeSyncItem } from "../../../api/fileManagementApi";

export type Direction = 0 | 1 | "both";
type Action = "copy" | "create_directory" | "copy_replace" | "move_to_trash";
export interface Step { index: number; source: 0 | 1; action: Action }

export function planSteps(items: TreeSyncItem[], direction: Direction, overwrite: boolean, mirror: boolean, excluded: Set<string>) {
  const steps = new Map<number, Step>();
  // Parents sort before descendants in the backend plan. Never include children
  // below a blocked or excluded folder, even when they look like new files.
  const blocked = new Set<string>();
  for (const [index, item] of items.entries()) {
    const { path, state, present, directory } = item;
    const parent = path.substring(0, path.lastIndexOf("/"));
    // Mirror never creates folders, and the backend verifies every parent on both sides.
    const missingMirrorParent = mirror && directory && (!present[0] || !present[1]);
    if (missingMirrorParent || blocked.has(parent) || excluded.has(path) ||
        !["first", "changedLeft", "changedRight", "deletedLeft", "deletedRight"].includes(state)) {
      if (directory) blocked.add(path);
      continue;
    }
    let source: 0 | 1;
    if (direction === "both") {
      if (state === "changedLeft") source = 0;
      else if (state === "changedRight") source = 1;
      else if (state === "first" && present[0] !== present[1]) source = present[0] ? 0 : 1;
      else continue;
    } else source = direction;
    if (mirror) {
      if (direction !== "both" && !directory && !present[source] && present[1-source] &&
        state === (source === 0 ? "deletedLeft" : "deletedRight")) {
        steps.set(index, { index, source, action: "move_to_trash" });
      }
    } else if (present[source] && !present[1-source]) {
      steps.set(index, { index, source, action: directory ? "create_directory" : "copy" });
    } else if (!directory && overwrite && present[0] && present[1]) {
      steps.set(index, { index, source, action: "copy_replace" });
    }
  }
  return steps;
}

export async function executeSteps(id: string, steps: Step[], cancelled: () => boolean, progress: (done: number) => void) {
  const retry: Step[] = [];
  const failed = new Set<number>();
  let completed = 0;
  for (const step of steps) {
    if (cancelled()) break;
    try {
      const preview = await api.previewTreeStep(id, step.index, step.source, step.action === "move_to_trash");
      if (cancelled()) break;
      const row = preview.rows[0];
      if (preview.rows.length !== 1 || row.error || row.skipped || !row.preview ||
          row.preview.operation_type !== step.action || row.preview.is_executable === false) throw Error("blocked");
      const result = await api.executeTransfer({ previewId: preview.id, confirmed: true });
      if (result.logs.length !== 1 || result.logs[0].status !== "success") throw Error("failed");
    } catch {
      failed.add(step.index);
      retry.push(step);
    }
    completed++;
    if (completed % 10 === 0 || completed < 10) progress(completed);
  }
  return { retry, failed, completed, remaining: steps.slice(completed) };
}
