import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export function buildEngine(directory, target = 'web') {
  const cwd = fileURLToPath(new URL('../..', import.meta.url));
  const arch = 'wasm32-unknown-unknown';
  execFileSync(
    'cargo',
    [
      'build',
      '--locked',
      '-p',
      'vimmer-engine',
      '--lib',
      '--profile',
      'preview-release',
      '--target',
      arch,
      '--target-dir',
      join(cwd, 'target'),
    ],
    { cwd, stdio: 'inherit', env: { ...process.env, RUSTFLAGS: '--cfg getrandom_backend="wasm_js"' } },
  );
  execFileSync(
    'wasm-bindgen',
    ['--target', target, '--out-dir', directory, join(cwd, 'target', arch, 'preview-release/vimmer_engine.wasm')],
    { stdio: 'inherit' },
  );
}

let loaded;
export function nodeEngine() {
  if (loaded) return loaded;
  const tmp = mkdtempSync(join(tmpdir(), 'vimmer-engine-'));
  try {
    buildEngine(tmp, 'nodejs');
    return (loaded = createRequire(import.meta.url)(join(tmp, 'vimmer_engine.js')));
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}
