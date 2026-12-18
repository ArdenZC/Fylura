import { useEffect, useRef, type UIEvent } from "react";

// Keep the native scroll target and its gutter stable when the thumb hides.
export function useScrollActivity() {
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  return (event: UIEvent<HTMLElement>) => {
    const surface = event.currentTarget;
    surface.dataset.scrolling = "true";
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => { delete surface.dataset.scrolling; }, 800);
  };
}
