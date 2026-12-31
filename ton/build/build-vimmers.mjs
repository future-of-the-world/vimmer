import { collectionAddress, publicRpc, tonNetwork } from '../protocol/network.mjs';
import testnet from '../../deploy/testnet.json' with { type: 'json' };
import { collectionHashes, deploymentHashes } from '../protocol/contract-releases.mjs';
import { build } from 'esbuild';
import { code } from '../cli/testnet.mjs';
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

const config = liveConfig();
// Existing deployments keep their compiled layout until a registry collection
// is explicitly selected by its deployment plan's code hash.
const legacy = (await code('collection')).hash().toString('hex');
config.collectionCodeHash = process.env.VIMMER_TON_COLLECTION_CODE_HASH ?? legacy;
if (config.collectionCodeHash !== legacy) {
  if (
    !collectionHashes.includes(config.collectionCodeHash) ||
    deploymentHashes.collection !== (await code('mint/collection')).hash().toString('hex')
  ) {
    throw Error('Unrecognized collection code hash');
  }
  config.mintCode = {};
  if (config.network === 'testnet' && config.vimmersAddress === testnet.collection)
    config.mintPolicies = testnet.mintPolicies;
  for (const component of ['initializer', 'page', 'item']) {
    const compiled = await code('mint/' + component);
    config.mintCode[component] = compiled.hash().toString('hex');
    if (component === 'item') {
      const cells = new Set();
      function count(cell) {
        const hash = cell.hash().toString('hex');
        if (cells.has(hash)) return;
        cells.add(hash);
        cell.refs.forEach(count);
      }
      count(compiled);
      config.itemCells = cells.size;
    }
    if (component === 'initializer') config.initializer = compiled.toBoc().toString('base64');
  }
  for (const component of ['controller', 'pricing', 'validator']) {
    config[component + 'CodeHash'] = (await code('mint/' + component)).hash().toString('hex');
  }
}
await build({
  absWorkingDir: fileURLToPath(new URL('..', import.meta.url)),
  entryPoints: ['gallery/vimmers-live.mjs'],
  outfile,
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  legalComments: 'inline',
  inject: ['./protocol/vimmers-buffer.mjs'],
  // The deploy check reads the same configuration the gallery uses, without
  // executing the staged bundle or relying on the deploy shell's environment.
  banner: { js: `const VIMMER_TON_CONFIG = ${JSON.stringify(config)};` },
});
