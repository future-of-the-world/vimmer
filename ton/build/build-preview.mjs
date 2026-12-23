import { build } from 'esbuild';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { code } from '../cli/testnet.mjs';

// Use the exact public configuration of the verified gallery, not the deploy shell.
const [bundle, directory] = process.argv.slice(2);
const header = /^const VIMMER_TON_CONFIG = (\{[^\n]+\});\n/.exec(readFileSync(bundle, 'utf8'));
if (!header) throw Error('Missing staged Vimmers configuration');
const config = JSON.parse(header[1]);
const cwd = fileURLToPath(new URL('../..', import.meta.url));
if (config.controllerCodeHash) {
  const initializer = await code('core/initializer');
  if (initializer.hash().toString('hex') !== config.mintCode.initializer) throw Error('Wrong staged initializer');
  await build({
    absWorkingDir: join(cwd,'ton'),
    entryPoints: ['worker/gallery-worker.mjs'],
    outfile: resolve(directory,'discovery.mjs'),
    bundle:true, minify:true, format:'esm', target:'es2022',
    inject:['./protocol/vimmers-buffer.mjs'],
    define:{VIMMER_TON_CONFIG:JSON.stringify(config),
      VIMMER_INITIALIZER:JSON.stringify(initializer.toBoc().toString('base64'))},
  });
}
const target = resolve(cwd, 'target');
const arch = 'wasm32-unknown-unknown';
execFileSync('cargo', ['build', '--locked', '-p', 'vimmer-webp', '--profile', 'webp-release',
  '--target', arch, '--target-dir', target], {
  cwd, stdio: 'inherit',
  // Workers support Wasm SIMD. Limit vectorization to the preview build.
  env: { ...process.env, RUSTFLAGS: `${process.env.RUSTFLAGS ?? ''} -Ctarget-feature=+simd128` },
});
execFileSync('wasm-bindgen', ['--target', 'web', '--out-dir', directory,
  join(target, arch, 'webp-release/vimmer_webp.wasm')], { stdio: 'inherit' });

await build({
  absWorkingDir: join(cwd, 'ton'),
  entryPoints: ['worker/preview-worker.mjs'],
  outfile: resolve(directory, 'worker.mjs'),
  bundle: true, minify: true, format: 'esm', target: 'es2022',
  inject: ['./protocol/vimmers-buffer.mjs'],
  define: { VIMMER_TON_CONFIG: JSON.stringify(config) },
  external: ['./vimmer_webp_bg.wasm'],
  plugins: [{
    name: 'renderer',
    setup(build) {
      build.onResolve({ filter: /^\.\/vimmer_webp\.js$/ }, () => ({ path: resolve(directory, 'vimmer_webp.js') }));
    },
  }],
});
