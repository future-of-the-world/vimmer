// Compile only public, release-pinned cells. No wallet or network access at runtime.
import { writeFileSync } from 'node:fs';
import { Address } from '@ton/core';
import { code } from '../cli/testnet.mjs';
import { deploymentHashes, geometryValidators } from '../protocol/contract-releases.mjs';
import { pricingData } from '../protocol/mint-pricing.mjs';
import { registryData } from '../protocol/collection-registry.mjs';

const cells = {};
for (const [role, hash] of Object.entries(deploymentHashes)) {
  const cell = await code('mint/' + role);
  if (cell.hash().toString('hex') !== hash) throw Error('Unexpected ' + role + ' release');
  cells[role] = cell;
}
// Reuse the release's exact funding policy, registry templates and preview defaults.
const zero = new Address(0, Buffer.alloc(32));
const [funding, targets] = pricingData(zero, zero, 50_000_000n).refs;
const [, prefix, extension, routing] = registryData(zero, zero, cells.item, cells.initializer, cells.page, 'testnet')
  .refs[0].refs;
const { collection, controller, pricing, validator, item } = cells;
const bundle = { collection, controller, pricing, validator, item, prefix, extension, routing, funding, targets };
const encoded = Object.fromEntries(Object.entries(bundle).map(([key, cell]) => [key, cell.toBoc().toString('base64')]));
writeFileSync(process.argv[2], JSON.stringify({ cells: encoded, geometryValidators }));
