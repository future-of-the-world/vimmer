import { build } from 'esbuild';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildEngine } from './data-engine.mjs';

// Use the exact public configuration of the verified gallery, not the deploy shell.
const [bundle, directory] = process.argv.slice(2);
const header = /^const VIMMER_TON_CONFIG = (\{[^\n]+\});\n/.exec(readFileSync(bundle, 'utf8'));
if (!header) throw Error('Missing staged Vimmers configuration');
const config = JSON.parse(header[1]);
const cwd = fileURLToPath(new URL('../..', import.meta.url));
const target = resolve(cwd, 'target');
const arch = 'wasm32-unknown-unknown';
execFileSync(
  'cargo',
  ['build', '--locked', '-p', 'vimmer-webp', '--profile', 'webp-release', '--target', arch, '--target-dir', target],
  {
    cwd,
    stdio: 'inherit',
    // Workers support Wasm SIMD. Limit vectorization to the preview build.
    env: { ...process.env, RUSTFLAGS: `${process.env.RUSTFLAGS ?? ''} -Ctarget-feature=+simd128` },
  },
);
execFileSync(
  'wasm-bindgen',
  ['--target', 'web', '--out-dir', directory, join(target, arch, 'webp-release/vimmer_webp.wasm')],
  { stdio: 'inherit' },
);

const worker = {
  absWorkingDir: join(cwd, 'ton'),
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  inject: ['./protocol/vimmers-buffer.mjs'],
  external: ['./vimmer_webp_bg.wasm', './vimmer_engine_bg.wasm'],
  plugins: [
    {
      name: 'wasm-bindings',
      setup(build) {
        build.onResolve({ filter: /^\.\/vimmer_engine\.js$/ }, () => ({
          path: resolve(directory, 'vimmer_engine.js'),
        }));
        build.onResolve({ filter: /^\.\/vimmer_webp\.js$/ }, () => ({ path: resolve(directory, 'vimmer_webp.js') }));
      },
    },
  ],
};

buildEngine(directory);
if (config.controllerCodeHash) {
  await build({
    ...worker,
    entryPoints: ['worker/gallery-worker.mjs'],
    outfile: resolve(directory, 'discovery.mjs'),
    define: { VIMMER_TON_CONFIG: JSON.stringify(config) },
  });
}

await build({
  ...worker,
  entryPoints: ['worker/preview-worker.mjs'],
  outfile: resolve(directory, 'worker.mjs'),
  define: { VIMMER_TON_CONFIG: JSON.stringify(config) },
});
