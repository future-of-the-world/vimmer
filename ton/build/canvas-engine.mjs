// Unsigned CLI plans and sandbox oracles use the same Rust engine as the gallery.
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

let engine;
export function canvasEngine() {
  if (engine) return engine;
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const tmp = mkdtempSync(join(tmpdir(), 'vimmer-mint-wasm-'));
  try {
    const cargo = args => execFileSync('cargo', args, { cwd: root, encoding: 'utf8' });
    const { target_directory } = JSON.parse(cargo(['metadata', '--no-deps', '--format-version', '1']));
    cargo([
      'build',
      '--locked',
      '-p',
      'vimmer-script',
      '--lib',
      '--profile',
      'preview-release',
      '--target',
      'wasm32-unknown-unknown',
      '--features',
      'preview-wasm',
    ]);
    execFileSync('wasm-bindgen', [
      join(target_directory, 'wasm32-unknown-unknown/preview-release/vimmer_script.wasm'),
      '--target',
      'nodejs',
      '--out-dir',
      tmp,
    ]);
    engine = createRequire(import.meta.url)(join(tmp, 'vimmer_script.js'));
    return engine;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}
