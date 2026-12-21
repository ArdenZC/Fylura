// A wheel stream includes the momentum tail. Commit at most once until idle.
export function historySwipe() {
  let last = -Infinity, x = 0, y = 0, locked = false;
  return (event: WheelEvent, eligible: boolean) => {
    if (event.timeStamp - last > 280) {
      x = y = 0;
      locked = false;
    }
    last = event.timeStamp;
    if (!eligible || event.deltaMode !== 0 || event.ctrlKey || event.altKey || event.shiftKey ||
        event.metaKey || event.buttons || event.defaultPrevented) locked = true;
    if (locked) return;
    x += event.deltaX;
    y += Math.abs(event.deltaY);
    if (y > 12 && y >= Math.abs(x)) locked = true;
    if (locked || Math.abs(x) < 100 || Math.abs(x) < y * 3) return;
    locked = true;
    return x < 0 ? "back" : "forward";
  };
}

export function edgeSpeed(y: number, top: number, bottom: number) {
  if (y < top || y > bottom || bottom <= top) return 0;
  const band = Math.min(44, (bottom - top) / 4);
  const amount = Math.max(0, 1 - Math.min(y - top, bottom - y) / band);
  return amount === 0 ? 0 : (y < (top + bottom) / 2 ? -1 : 1) * 680 * amount ** 2;
}
