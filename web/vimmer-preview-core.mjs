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

export async function validateMintVma(bytes, { bytes: maxBytes, strokes }) {
  (await loadEngine()).validate_mint_vma(bytes, maxBytes, strokes);
}

export async function compileVmsToVma(source) {
  return (await loadEngine()).compile_vms(source);
}

// Half-cell bounds of the visible ink, not the pen's travel or fitted zoom.
function inkBounds(records, stride = 5) {
  let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
  const include = (x, y) => {
    left = Math.min(left, x);
    right = Math.max(right, x);
    top = Math.min(top, -y);
    bottom = Math.max(bottom, -y);
  };
  for (let i = 0; i < records.length; i += stride) {
    const flags = records[i + 4];
    // Include each endpoint only for a line or a dot at that endpoint.
    if (flags & 3) include(records[i], records[i + 1]);
    if (flags & 5) include(records[i + 2], records[i + 3]);
  }
  if (left === Infinity) return null;
  const radius = worldInkWidth / 2;
  return { left: left - radius, top: top - radius,
    width: right - left + worldInkWidth, height: bottom - top + worldInkWidth };
}

// Match Canvas export: a round pen and a tight viewBox enclosing the ink.
export async function renderVmaPreview(svg, bytes) {
  const { preview_vma } = await loadEngine();
  const records = preview_vma(bytes);
  const bounds = inkBounds(records);
  if (!bounds) throw new Error('Empty drawing');
  const { left, top, width, height } = bounds;
  const radius = worldInkWidth / 2;
  const lines = [], dots = [];
  let offAxis = false;
  for (let i = 0; i < records.length; i += 5) {
    const [x, y, u, v, flags] = records.subarray(i, i + 5);
    if (flags & 1) {
      lines.push(`M${x} ${-y}L${u} ${-v}`);
      if (x !== u && y !== v && Math.abs(u - x) !== Math.abs(v - y)) offAxis = true;
    } else dots.push(`M${x - radius} ${-y}a${radius} ${radius} 0 1 0 ${worldInkWidth} 0a${radius} ${radius} 0 1 0 ${-worldInkWidth} 0Z`);
  }
  svg.setAttribute('viewBox', [left, top, width, height].join(' '));
  const color = '#303532';
  const dotPath = svg.ownerDocument.createElementNS(svg.namespaceURI, 'path');
  dotPath.setAttribute('fill', color);
  dotPath.setAttribute('d', dots.join(''));
  const linePath = svg.ownerDocument.createElementNS(svg.namespaceURI, 'path');
  linePath.setAttribute('fill', 'none');
  linePath.setAttribute('stroke', color);
  linePath.setAttribute('stroke-width', worldInkWidth);
  linePath.setAttribute('stroke-linecap', 'round');
  linePath.setAttribute('d', lines.join(''));
  svg.replaceChildren(dotPath, linePath);
  // Return the same ink bounds in cells, independent of the fitted preview.
  return { width: width / 2, height: height / 2, offAxis };
}

export async function renderDraftPreview(svg, bytes) {
  (await loadEngine()).validate_draft_vma(bytes);
  return renderVmaPreview(svg, bytes);
}

function layout(records, stride, width, height, exactInk) {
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
  const strokeExtent = exactInk ? worldInkWidth : 0;
  const scale = Math.min((width - 76 * unit) / Math.max(1, maxX - minX + strokeExtent),
    (height - 76 * unit) / Math.max(1, maxY - minY + strokeExtent), 56 * unit);
  const previewDuration = Math.max(1300, Math.min(7200, total * 210));
  let shift = 0;
  for (let i = 0; i < times.length; i++) {
    const end = times[i] / total * previewDuration;
    const moveMs = stride === 7 && records[i * stride + 6];
    if (moveMs) {
      times[i] = (times[i - 1] ?? 0) + moveMs;
      shift = times[i] - end;
    } else {
      times[i] = end + shift;
    }
  }
  const xToPixel = x => width / 2 + (x - (minX + maxX) / 2) * scale;
  const yToPixel = y => height / 2 - (y - (minY + maxY) / 2) * scale;
  const points = records.slice();
  for (let i = 0; i < points.length; i += stride) {
    points[i] = xToPixel(records[i]);
    points[i + 1] = yToPixel(records[i + 1]);
    points[i + 2] = xToPixel(records[i + 2]);
    points[i + 3] = yToPixel(records[i + 3]);
  }
  // Thumbnails cap pen width unless exact proportions were requested.
  const inkWidth = exactInk ? worldInkWidth * scale : Math.min(worldInkWidth * scale, 5 * unit);
  return { points, times, duration: times.at(-1), inkWidth };
}

function addDot(path, x, y, r) {
  path.moveTo(x + r, y);
  path.arc(x, y, r, 0, 2 * Math.PI);
  path.closePath();
}

function paint(ctx, { points, times, inkWidth }, stride, width, height, elapsed, showPen, ink, pen) {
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
  for (let i = 0, t = 0; i < points.length; i += stride, t++) {
    const [x, y, u, v, flags] = points.subarray(i, i + stride);
    const start = times[t - 1] ?? 0;
    const uTime = Math.min(1, (elapsed - start) / (times[t] - start));
    // Match Canvas smoothstep for individual moves, not cycle playback.
    const p = stride === 7 && points[i + 6] ? uTime * uTime * (3 - 2 * uTime) : uTime;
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

function createRenderer(canvas, records, still, { ink = '#424940', pen = ink, exactInk = false } = {}, stride = 5) {
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('A Canvas 2D context is required');
  let width, height, picture;
  const measure = () => {
    if (width !== canvas.width || height !== canvas.height) {
      ({ width, height } = canvas);
      picture = layout(records, stride, width, height, exactInk);
    }
  };
  const renderer = {
    get inkSize() {
      const bounds = inkBounds(records, stride);
      return bounds && { width: bounds.width / 2, height: bounds.height / 2 };
    },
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
  if (stride === 7) {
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

// Practice adds the release offset and Canvas duration (zero for recorded moves).
export async function createVmsPractice(canvas, source) {
  const { preview_vms } = await loadEngine();
  return createRenderer(canvas, preview_vms(source, true), false, undefined, 7);
}

/** Render a compiled still picture; VMA does not store movement order or timing. */
export async function createVmaPreview(canvas, bytes, options) {
  const { preview_vma } = await loadEngine();
  return createRenderer(canvas, preview_vma(bytes), true, options);
}
