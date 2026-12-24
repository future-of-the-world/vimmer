// One instance per isolate, shared by identity checks and WebP rendering.
import { initSync, drawing_id, webp } from './vimmer_webp.js';
import wasm from './vimmer_webp_bg.wasm';

let engine;
export function drawingId(bytes) {
  engine ??= initSync({module:wasm});
  return drawing_id(bytes);
}
export function render(bytes) {
  engine ??= initSync({module:wasm});
  return webp(bytes);
}
