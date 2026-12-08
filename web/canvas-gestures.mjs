const zoomLevels = [0.5, 0.75, 1, 1.5, 2, 3, 4];
const panLimit = 1_000_000;
const clampPan = value => Math.max(-panLimit, Math.min(panLimit, value));

export function bindCanvasGestures(surface, zoomOut, zoomIn, setView) {
  if (typeof setView !== "function") return false;
  let drag = null;
  let level = zoomLevels.indexOf(1), x = 0, y = 0;
  const apply = () => setView(x, y, zoomLevels[level]);
  const zoomBy = step => {
    const next = Math.min(zoomLevels.length - 1, Math.max(0, level + step));
    if (next === level) return;
    level = next;
    zoomOut.disabled = level === 0;
    zoomIn.disabled = level === zoomLevels.length - 1;
    apply(); // Keep the current drawing point at the center.
  };
  zoomOut.addEventListener("click", () => zoomBy(-1));
  zoomIn.addEventListener("click", () => zoomBy(1));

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
    x = clampPan(x + dx / zoomLevels[level]);
    y = clampPan(y + dy / zoomLevels[level]);
    apply();
  });
  return true;
}
