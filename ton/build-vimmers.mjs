import { collectionAddress, publicRpc, tonNetwork } from './network.mjs';
import { build } from 'esbuild';
import { protocolVersion } from './client.mjs';
import { fileURLToPath } from 'node:url';

const [outfile] = process.argv.slice(2);

function liveConfig() {
  // This configuration is public: never put an API key here.
  const { VIMMER_TON_VIMMERS_ADDRESS, VIMMER_TON_NETWORK: network, VIMMER_TON_RPC } = process.env;
  const target = tonNetwork(network);
  if (!VIMMER_TON_VIMMERS_ADDRESS) throw new Error('Set VIMMER_TON_VIMMERS_ADDRESS to the deployed Vimmers contract');
  const address = collectionAddress(VIMMER_TON_VIMMERS_ADDRESS, target);
  return { network, rpc: publicRpc(target, VIMMER_TON_RPC), vimmersAddress: address.toRawString() };
}

await build({
  absWorkingDir: fileURLToPath(new URL('.', import.meta.url)),
  entryPoints: ['vimmers-live.mjs'],
  outfile,
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  legalComments: 'inline',
  inject: ['./vimmers-buffer.mjs'],
  // The deploy check reads the same configuration the gallery uses, without
  // executing the staged bundle or relying on the deploy shell's environment.
  banner: { js: `const VIMMER_TON_CONFIG = ${JSON.stringify({...liveConfig(), protocol: String(protocolVersion)})};` },
});
