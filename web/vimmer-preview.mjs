// A VMS preview animates actual movement, including travel without ink.
// A VMA preview is a still, since compiled pictures do not store playback order.
let engine;
function loadEngine() {
  return engine ??= import('./vimmer.js').then(async wasm => {
    await wasm.default();
    return wasm;
  });
}

async function loadPicture(element) {
  const wasm = await loadEngine();
  const src = element.getAttribute('src');
  if (!src) return { records: wasm.preview_vms(element.getAttribute('script') ?? ''), still: false };
  const url = new URL(src, document.baseURI);
  const still = url.pathname.endsWith('.vma');
  if (!still && !url.pathname.endsWith('.vms')) throw new Error('Expected a .vms or .vma file');
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Preview request failed (${response.status})`);
  const records = still
    ? wasm.preview_vma(new Uint8Array(await response.arrayBuffer()))
    : wasm.preview_vms(await response.text());
  return { records, still };
}

const width = 480;
const height = 270;
const stride = 5;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const visibility = new IntersectionObserver(entries => {
  for (const entry of entries) entry.target.setVisible(entry.isIntersecting);
});

function layout({ records, still }) {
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
  if (!times.length) return { points: [], times, duration: 0, still };
  const scale = Math.min((width - 76) / Math.max(1, maxX - minX),
    (height - 76) / Math.max(1, maxY - minY), 56);
  const duration = Math.max(1300, Math.min(7200, total * 210));
  const xToPixel = x => width / 2 + (x - (minX + maxX) / 2) * scale;
  const yToPixel = y => height / 2 - (y - (minY + maxY) / 2) * scale;
  const points = records.slice();
  for (let i = 0; i < points.length; i += stride) {
    points[i] = xToPixel(records[i]);
    points[i + 1] = yToPixel(records[i + 1]);
    points[i + 2] = xToPixel(records[i + 2]);
    points[i + 3] = yToPixel(records[i + 3]);
  }
  return { points, times: times.map(t => t / total * duration), duration, still };
}

function dot(ctx, x, y, r) {
  ctx.beginPath();
  ctx.arc(x, y, r, 0, 2 * Math.PI);
  ctx.fill();
}

function paint(ctx, { points, times }, elapsed, showPen) {
  ctx.clearRect(0, 0, width, height);
  ctx.strokeStyle = ctx.fillStyle = '#424940';
  ctx.lineWidth = 5;
  ctx.lineCap = 'round';
  let tip;
  for (let i = 0, t = 0; i < points.length; i += stride, t++) {
    const [x, y, u, v, flags] = points.subarray(i, i + stride);
    const start = times[t - 1] ?? 0;
    const p = Math.min(1, (elapsed - start) / (times[t] - start));
    tip = [x + p * (u - x), y + p * (v - y)];
    if (flags & 1) {
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.lineTo(...tip);
      ctx.stroke();
    }
    if (flags & 2) dot(ctx, x, y, 2.5);
    if (p === 1 && (flags & 4)) dot(ctx, u, v, 2.5);
    if (p < 1) break;
  }
  if (showPen && tip) {
    ctx.fillStyle = '#596e50';
    dot(ctx, ...tip, 8);
  }
}

class VimmerPreview extends HTMLElement {
  #canvas;
  #visible = false;
  #picture;
  #loading;
  #frame;

  constructor() {
    super();
    this.#canvas = document.createElement('canvas');
    this.#canvas.width = width;
    this.#canvas.height = height;
    this.#canvas.setAttribute('aria-hidden', 'true');
    const style = document.createElement('style');
    style.textContent = ':host{display:block} canvas{display:block;width:100%;height:auto}';
    this.attachShadow({ mode: 'open' }).append(style, this.#canvas);
  }

  connectedCallback() {
    reducedMotion.addEventListener('change', this.#render);
    visibility.observe(this);
  }

  disconnectedCallback() {
    reducedMotion.removeEventListener('change', this.#render);
    visibility.unobserve(this);
    this.setVisible(false);
  }

  setVisible(visible) {
    this.#visible = visible;
    if (visible && !this.#loading) {
      this.#loading = loadPicture(this).then(picture => {
        this.#picture = layout(picture);
        this.#render();
      }).catch(error => console.warn('Could not load Vimmer preview:', error));
    }
    this.#render();
  }

  #render = () => {
    cancelAnimationFrame(this.#frame);
    if (!this.#visible || !this.#picture) return;
    const ctx = this.#canvas.getContext('2d');
    if (!ctx) return;
    const picture = this.#picture;
    if (picture.still || reducedMotion.matches || !picture.duration) {
      paint(ctx, picture, Infinity, false);
      return;
    }
    let start;
    const draw = now => {
      start ??= now;
      paint(ctx, picture, (now - start) % (picture.duration + 1000), true);
      this.#frame = requestAnimationFrame(draw);
    };
    this.#frame = requestAnimationFrame(draw);
  };
}

customElements.define('vimmer-preview', VimmerPreview);
