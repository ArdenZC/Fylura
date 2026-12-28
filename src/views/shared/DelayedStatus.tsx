import { useEffect, useState, type ReactNode } from "react";

function useSlowRead() {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setVisible(true), 150);
    return () => window.clearTimeout(timer);
  }, []);
  return visible;
}

// An inline progress card owns its own role. Don't insert a temporary row for
// quick reads. Execution, confirmation and failure feedback remain immediate.
export function DelayedProgress({ children }: { children: ReactNode }) {
  return useSlowRead() ? children : null;
}

// Reserve the layout immediately. Only announce a pending read if it lasts
// long enough to be meaningful, independent of the user's motion preference.
export function DelayedStatus({ children, className }: { children: ReactNode; className?: string }) {
  const visible = useSlowRead();
  return (
    <div role="status" className={className} style={visible ? undefined : { visibility: "hidden" }}>
      {children}
    </div>
  );
}
