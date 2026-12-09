const zoomOutFactors = [1, 2, 3, 5, 10, 20, 30];
const panLimit = 1_000_000;
const clampPan = value => Math.max(-panLimit, Math.min(panLimit, value));

export function bindCanvasGestures(surface, zoomOut, zoomIn, setView, moveMap) {
  if (typeof setView !== "function") return false;
  let drag = null, map = null;
  let level = 0, x = 0, y = 0;
  const last = zoomOutFactors.length - 1;
  const apply = () => setView(x, y, 1 / zoomOutFactors[level]);
  const canZoom = step => map
    ? (step > 0 ? map.canZoomOut : map.canZoomIn)
    : (step > 0 ? level < last : level > 0);
  const buttons = [[zoomOut, 1], [zoomIn, -1]];
  const syncButtons = () => {
    for (const [button, step] of buttons) button.setAttribute("aria-disabled", String(!canZoom(step)));
  };
  const zoomBy = step => {
    if (!canZoom(step)) return;
    if (map) {
      moveMap(0, 0, -step);
      return;
    }
    level += step;
    syncButtons();
    apply(); // Keep the current drawing point at the center.
  };
  syncButtons();
  for (const [button, step] of buttons) {
    button.addEventListener("click", () => zoomBy(step));
    // Keep capped buttons hit-testable so Safari cannot turn extra taps into page zoom.
    const suppressPageGesture = event => {
      if (!canZoom(step) && event.cancelable) event.preventDefault();
    };
    button.addEventListener("touchstart", suppressPageGesture, { passive: false });
    // The browser can deliver an uncancelable start but a cancelable end.
    button.addEventListener("touchend", suppressPageGesture, { passive: false });
  }

  surface.addEventListener("pointerdown", event => {
    if (event.pointerType !== "touch") return;
    // A second finger cancels the pan; only a fresh primary touch starts one.
    if (!event.isPrimary) {
      drag = null;
      return;
    }
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY };
    surface.setPointerCapture(event.pointerId);
  });
  const end = event => {
    if (drag?.id === event.pointerId) drag = null;
  };
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
    surface.addEventListener(type, end);
  }
  surface.addEventListener("pointermove", event => {
    if (drag?.id !== event.pointerId) return;
    const dx = drag.x - event.clientX, dy = drag.y - event.clientY;
    if (dx === 0 && dy === 0) return;
    drag.x = event.clientX;
    drag.y = event.clientY;
    if (map) {
      moveMap(dx, dy, 0);
      return;
    }
    x = clampPan(x + dx * zoomOutFactors[level]);
    y = clampPan(y + dy * zoomOutFactors[level]);
    apply();
  });
  return {
    setFullmap(open, canZoomOut, canZoomIn) {
      if (Boolean(map) !== open) drag = null;
      map = open && moveMap ? { canZoomOut, canZoomIn } : null;
      syncButtons();
    },
  };
}
