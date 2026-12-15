import { Address } from '@ton/core';
import { build } from 'esbuild';
import { protocolVersion } from './client.mjs';
import { fileURLToPath } from 'node:url';

const [outfile] = process.argv.slice(2);

function liveConfig() {
  // This configuration is public: never put an API key here.
  const { VIMMER_TON_VIMMERS_ADDRESS, VIMMER_TON_NETWORK: network, VIMMER_TON_RPC } = process.env;
  if (network !== 'testnet') throw new Error('Set VIMMER_TON_NETWORK=testnet; minting is testnet-only');
  if (!VIMMER_TON_VIMMERS_ADDRESS) throw new Error('Set VIMMER_TON_VIMMERS_ADDRESS to the deployed Vimmers contract');
  const address = Address.parse(VIMMER_TON_VIMMERS_ADDRESS);
  const host = 'testnet.toncenter.com';
  const rpc = new URL(VIMMER_TON_RPC ?? `https://${host}/api/v2/runGetMethod`);
  if (rpc.protocol !== 'https:' || rpc.username || rpc.password || rpc.search || rpc.hash) {
    throw new Error('VIMMER_TON_RPC must be a public HTTPS runGetMethod endpoint without credentials or query parameters');
  }
  if (['testnet.toncenter.com', 'toncenter.com'].includes(rpc.hostname) && rpc.hostname !== host) {
    throw new Error('TON Center RPC does not match VIMMER_TON_NETWORK');
  }
  return { network, rpc: rpc.href, vimmersAddress: address.toRawString() };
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
