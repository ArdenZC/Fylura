import type { TransferAction } from "../../../api/fileManagementApi";

// WebView-local diagnostics only. Never collect paths, keystrokes or transfer IDs.
export const OPERATION_TIMING = "fylura:operation-timing";
type Phase = "preview" | "execute" | "completed" | "refreshed" | "history" | "interaction" | "stall" | "waiting";
let stopPrevious: (() => void) | undefined;

export function observeTransfer(action: TransferAction) {
  // A bulk transfer can advance through many short batches in three seconds.
  stopPrevious?.();
  const start = performance.now();
  let previous = start;
  let frame = 0;
  let watching = true;
  let completed = false;
  let input = false;
  let tail: number | undefined;
  const waiting = window.setTimeout(() => emit("waiting"), 3000);
  const events = ["pointerdown", "keydown", "click", "wheel"];
  function emit(phase: Phase, duration?: number) {
    if (!watching) return;
    const detail = { action, phase, elapsedMs: Math.round(performance.now() - start),
      ...(duration == null ? {} : { durationMs: Math.round(duration) }) };
    window.dispatchEvent(new CustomEvent(OPERATION_TIMING, { detail }));
  }
  function reset() { previous = performance.now(); }
  function tick() {
    if (!watching) return;
    const now = performance.now();
    if (!document.hidden && now - previous >= 500) emit("stall", now - previous);
    previous = now;
    frame = requestAnimationFrame(tick);
  }
  function nextInput() {
    if (input || document.hidden) return;
    input = true;
    const time = performance.now();
    requestAnimationFrame(() => emit("interaction", performance.now() - time));
  }
  function stop() {
    if (stopPrevious === stop) stopPrevious = undefined;
    window.clearTimeout(tail);
    window.clearTimeout(waiting);
    watching = false;
    cancelAnimationFrame(frame);
    document.removeEventListener("visibilitychange", reset);
    for (const event of events) window.removeEventListener(event, nextInput, true);
  }
  document.addEventListener("visibilitychange", reset);
  stopPrevious = stop;
  frame = requestAnimationFrame(tick);
  emit("preview");
  return {
    emit,
    complete() {
      if (!watching) return;
      completed = true;
      emit("completed");
      for (const event of events) window.addEventListener(event, nextInput, { capture: true, passive: true });
    },
    finish() {
      window.clearTimeout(waiting);
      if (!watching) return;
      if (completed) tail = window.setTimeout(stop, 3000);
      else stop();
    }
  };
}
