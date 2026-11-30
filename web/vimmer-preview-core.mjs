// Standalone Canvas 2D previews. No DOM globals, WebGL, audio, or game runtime.
// Preview traces use half-cells: live ink diameter / half-cell size (2 * INK_RADIUS / (CELL / 2)).
const worldInkWidth = 30 * 2 / (80 / 2);
let engine;
function loadEngine() {
  return engine ??= import('./vimmer_preview_engine.js').then(async wasm => {
    await wasm.default();
    return wasm;
  });
}

function layout(records, stride, width, height) {
  const unit = Math.min(width, height) / 270;
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  let total = 0;
  const times = [];
  for (let i = 0; i < records.length; i += stride) {
    const [x, y, u, v] = records.subarray(i, i + 4);
    minX = Math.min(minX, x, u); maxX = Math.max(maxX, x, u);
    minY = Math.min(minY, y, v); maxY = Math.max(maxY, y, v);
    total += 1 + Math.min(3, Math.hypot(u - x, v - y) / 8);
    times.push(total);
  }
  if (!times.length) return { points: new Float64Array(), times, duration: 0, inkWidth: 0 };
  const scale = Math.min((width - 76 * unit) / Math.max(1, maxX - minX),
    (height - 76 * unit) / Math.max(1, maxY - minY), 56 * unit);
  const duration = Math.max(1300, Math.min(7200, total * 210));
  const xToPixel = x => width / 2 + (x - (minX + maxX) / 2) * scale;
  const yToPixel = y => height / 2 - (y - (minY + maxY) / 2) * scale;
  const points = records.slice();
  let hasEraser = false;
  for (let i = 0; i < points.length; i += stride) {
    points[i] = xToPixel(records[i]);
    points[i + 1] = yToPixel(records[i + 1]);
    points[i + 2] = xToPixel(records[i + 2]);
    points[i + 3] = yToPixel(records[i + 3]);
    hasEraser ||= Boolean(records[i + 4] & 8);
  }
  // Keep short demos from growing a giant pen when they are zoomed in.
  const inkWidth = Math.min(worldInkWidth * scale, 5 * unit);
  return { points, times: times.map(t => t / total * duration), duration, inkWidth,
    eraseTrace: hasEraser ? { records, xToPixel, yToPixel } : null };
}

function addDot(path, x, y, r) {
  path.moveTo(x + r, y);
  path.arc(x, y, r, 0, 2 * Math.PI);
  path.closePath();
}

// Use unscaled coordinates for exact comparisons. Erasure applies at the
// end of a leg, like live Canvas, and subtracts only collinear overlap.
function traceWithEraser({ records, xToPixel, yToPixel }, times, stride, elapsed, lines, dots, radius) {
  const spans = new Map();
  const stamps = new Map();
  const stamp = (x, y) => stamps.set(`${x}:${y}`, [x, y]);
  let tip;
  for (let i = 0, t = 0; i < records.length; i += stride, t++) {
    const [x, y, u, v, flags] = records.subarray(i, i + stride);
    const start = times[t - 1] ?? 0;
    const p = Math.min(1, (elapsed - start) / (times[t] - start));
    const end = [x + p * (u - x), y + p * (v - y)];
    tip = [xToPixel(end[0]), yToPixel(end[1])];
    if (flags & 1) {
      const vertical = x === u;
      const slope = vertical ? 0 : (v - y) / (u - x);
      const offset = vertical ? x : y - slope * x;
      const key = `${vertical}:${slope}:${offset}`;
      const line = spans.get(key) ?? [];
      const a = vertical ? y : x;
      const b = vertical ? v : u;
      const c = a + p * (b - a);
      const point = s => vertical ? [xToPixel(offset), yToPixel(s)]
        : [xToPixel(s), yToPixel(offset + slope * s)];
      const lo = Math.min(a, c), hi = Math.max(a, c);
      if (!(flags & 8)) {
        if (lo < hi) {
          if (!spans.has(key)) spans.set(key, line);
          line.push([lo, hi, point]);
        }
      } else {
        const retained = [];
        for (const [left, right, project] of line) {
          if (right <= lo || left >= hi) retained.push([left, right, project]);
          else {
            if (left < lo) retained.push([left, lo, project]);
            if (right > hi) retained.push([hi, right, project]);
          }
        }
        if (retained.length) spans.set(key, retained);
        else spans.delete(key);
        for (const [id, [sx, sy]] of stamps) {
          const at = vertical ? sy : sx;
          if ((vertical ? sx : sy - slope * sx) === offset && at >= lo && at <= hi) {
            stamps.delete(id);
          }
        }
      }
    }
    const mark = flags & 8 ? (x, y) => stamps.delete(`${x}:${y}`) : stamp;
    if (flags & 2) mark(x, y);
    if (p === 1 && (flags & 4)) mark(u, v);
    if (p < 1) break;
  }
  for (const line of spans.values()) {
    for (const [a, b, point] of line) {
      lines.moveTo(...point(a));
      lines.lineTo(...point(b));
    }
  }
  for (const [x, y] of stamps.values()) addDot(dots, xToPixel(x), yToPixel(y), radius);
  return tip;
}

function paint(ctx, { points, times, inkWidth, eraseTrace }, stride, width, height, elapsed, showPen, ink, pen) {
  const unit = Math.min(width, height) / 270;
  ctx.save();
  ctx.resetTransform();
  ctx.clearRect(0, 0, width, height);
  ctx.strokeStyle = ctx.fillStyle = ink;
  if (inkWidth > 0) ctx.lineWidth = inkWidth;
  ctx.lineCap = 'round';
  // Rasterize overlapping strokes together so subpixel scanlines don't leave light seams.
  const lines = new Path2D();
  const dots = new Path2D();
  let tip;
  if (eraseTrace) {
    tip = traceWithEraser(eraseTrace, times, stride, elapsed, lines, dots, inkWidth / 2);
  } else for (let i = 0, t = 0; i < points.length; i += stride, t++) {
    const [x, y, u, v, flags] = points.subarray(i, i + stride);
    const start = times[t - 1] ?? 0;
    const p = Math.min(1, (elapsed - start) / (times[t] - start));
    tip = [x + p * (u - x), y + p * (v - y)];
    if (flags & 1) {
      lines.moveTo(x, y);
      lines.lineTo(...tip);
    }
    if (flags & 2) addDot(dots, x, y, inkWidth / 2);
    if (p === 1 && (flags & 4)) addDot(dots, u, v, inkWidth / 2);
    if (p < 1) break;
  }
  ctx.stroke(lines);
  ctx.fill(dots);
  if (showPen && tip) {
    ctx.fillStyle = pen;
    ctx.beginPath();
    addDot(ctx, ...tip, 8 * unit);
    ctx.fill();
  }
  ctx.restore();
}

function createRenderer(canvas, records, still, { ink = '#424940', pen = ink } = {}, stride = 5) {
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('A Canvas 2D context is required');
  let width, height, picture;
  const measure = () => {
    if (width !== canvas.width || height !== canvas.height) {
      ({ width, height } = canvas);
      picture = layout(records, stride, width, height);
    }
  };
  const renderer = {
    get duration() {
      measure();
      return still ? 0 : picture.duration;
    },
    render(elapsedMs = Infinity, showPen = false) {
      measure();
      if (!width || !height) return;
      paint(ctx, picture, stride, width, height, still ? Infinity : Math.max(0, elapsedMs), !still && showPen, ink, pen);
    },
  };
  if (stride === 6) {
    renderer.timeAtOffset = offset => {
      measure();
      let i = 0;
      while (i < picture.times.length && records[i * stride + 5] <= offset) i++;
      return picture.times[i - 1] ?? 0;
    };
  }
  return renderer;
}

/** Make an ordered, seekable preview of inline Vimmerscript on a caller-owned canvas. */
export async function createVmsPreview(canvas, source, options) {
  const { preview_vms } = await loadEngine();
  return createRenderer(canvas, preview_vms(source, false), false, options);
}

// For guided input: the sixth field is the source offset that releases each move.
export async function createVmsPractice(canvas, source) {
  const { preview_vms } = await loadEngine();
  return createRenderer(canvas, preview_vms(source, true), false, undefined, 6);
}

/** Render a compiled still picture; VMA does not store movement order or timing. */
export async function createVmaPreview(canvas, bytes, options) {
  const { preview_vma } = await loadEngine();
  return createRenderer(canvas, preview_vma(bytes), true, options);
}
