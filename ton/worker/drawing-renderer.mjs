// One instance per isolate, shared by identity checks and WebP rendering.
import { initSync, drawing_id, webp } from './vimmer_webp.js';
import wasm from './vimmer_webp_bg.wasm';

// biome-ignore lint/correctness/noUnusedVariables: The ??= guard reads the cached initialization state.
let engine;
export function drawingId(bytes) {
  engine ??= initSync({ module: wasm });
  return drawing_id(bytes);
}
export function render(bytes) {
  engine ??= initSync({ module: wasm });
  return webp(bytes);
}
