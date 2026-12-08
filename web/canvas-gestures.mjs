const minZoom = 0.5;
const maxZoom = 4;
const panLimit = 1_000_000;

function sample(points) {
  const [a, b] = points.values();
  return b ? {
    x: (a.x + b.x) / 2,
    y: (a.y + b.y) / 2,
    span: Math.hypot(a.x - b.x, a.y - b.y),
  } : { ...a, span: 0 };
}

export function bindCanvasGestures(surface, setView) {
  if (typeof setView !== "function") return false;
  const points = new Map();
  let zoom = 1, x = 0, y = 0;
  surface.addEventListener("pointerdown", event => {
    if (event.pointerType !== "touch" || points.size >= 2) return;
    points.set(event.pointerId, { x: event.clientX, y: event.clientY });
    surface.setPointerCapture(event.pointerId);
  });
  const end = event => points.delete(event.pointerId);
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
    surface.addEventListener(type, end);
  }
  surface.addEventListener("pointermove", event => {
    if (!points.has(event.pointerId)) return;
    const before = sample(points);
    points.set(event.pointerId, { x: event.clientX, y: event.clientY });
    const after = sample(points);
    if (before.x === after.x && before.y === after.y && before.span === after.span) return;

    // Convert both midpoints to the same drawing point using the *clamped*
    // zoom. A drag and a pinch are the same transform when the span is fixed.
    const { left, top, width, height } = surface.getBoundingClientRect();
    const cx = left + width / 2, cy = top + height / 2;
    const nextZoom = Math.min(maxZoom, Math.max(minZoom,
      before.span > 0 ? zoom * after.span / before.span : zoom));
    x = Math.max(-panLimit, Math.min(panLimit, x + (before.x - cx) / zoom - (after.x - cx) / nextZoom));
    y = Math.max(-panLimit, Math.min(panLimit, y + (before.y - cy) / zoom - (after.y - cy) / nextZoom));
    zoom = nextZoom;
    setView(x, y, zoom);
  });
  return true;
}
