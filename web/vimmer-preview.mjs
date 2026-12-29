import { createVmsPreview, createVmaPreview } from './vimmer-preview-renderer.mjs';

async function loadPicture(element, canvas) {
  const src = element.getAttribute('src');
  if (!src) return createVmsPreview(canvas, element.getAttribute('script') ?? '');
  const url = new URL(src, document.baseURI);
  const still = url.pathname.endsWith('.vma');
  if (!still && !url.pathname.endsWith('.vms')) throw new Error('Expected a .vms or .vma file');
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Preview request failed (${response.status})`);
  return still
    ? createVmaPreview(canvas, new Uint8Array(await response.arrayBuffer()))
    : createVmsPreview(canvas, await response.text());
}

const width = 480;
const height = 270;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const visibility = new IntersectionObserver(entries => {
  for (const entry of entries) entry.target.setVisible(entry.isIntersecting);
});

class VimmerPreview extends HTMLElement {
  static observedAttributes = ['duration', 'loop-pause', 'hide-pen', 'static'];

  #canvas;
  #visible = false;
  #picture;
  #loading;
  #frame;

  constructor() {
    super();
    this.#canvas = document.createElement('canvas');
    this.#canvas.setAttribute('aria-hidden', 'true');
    const style = document.createElement('style');
    style.textContent = ':host{display:block} canvas{display:block;width:100%;height:auto}';
    this.attachShadow({ mode: 'open' }).append(style, this.#canvas);
  }

  connectedCallback() {
    const requestedWidth = Number(this.getAttribute('width'));
    const backingWidth =
      Number.isInteger(requestedWidth) && requestedWidth >= width ? Math.min(960, requestedWidth) : width;
    this.#canvas.width = backingWidth;
    this.#canvas.height = Math.round((backingWidth * height) / width);
    reducedMotion.addEventListener('change', this.#render);
    visibility.observe(this);
  }

  attributeChangedCallback() {
    this.#render();
  }

  disconnectedCallback() {
    reducedMotion.removeEventListener('change', this.#render);
    visibility.unobserve(this);
    this.setVisible(false);
  }

  setVisible(visible) {
    this.#visible = visible;
    if (visible && !this.#loading) {
      this.#loading = loadPicture(this, this.#canvas)
        .then(picture => {
          this.#picture = picture;
          this.#render();
        })
        .catch(error => console.warn('Could not load Vimmer preview:', error));
    }
    this.#render();
  }

  #render = () => {
    cancelAnimationFrame(this.#frame);
    if (!this.#visible || !this.#picture) return;
    const picture = this.#picture;
    const naturalDuration = picture.duration;
    if (this.hasAttribute('static') || reducedMotion.matches || !naturalDuration) {
      picture.render();
      return;
    }
    const requestedDuration = Number(this.getAttribute('duration'));
    const duration = Number.isFinite(requestedDuration) && requestedDuration > 0 ? requestedDuration : naturalDuration;
    const pause = Number(this.getAttribute('loop-pause') ?? 1000);
    const loopDuration = duration + (Number.isFinite(pause) && pause >= 0 ? pause : 1000);
    const showPen = !this.hasAttribute('hide-pen');
    let start;
    const draw = now => {
      start ??= now;
      const elapsed = (now - start) % loopDuration;
      const progress = Math.min(elapsed / duration, 1);
      picture.render(progress * naturalDuration, showPen);
      this.#frame = requestAnimationFrame(draw);
    };
    this.#frame = requestAnimationFrame(draw);
  };
}

if (!customElements.get('vimmer-preview')) customElements.define('vimmer-preview', VimmerPreview);
