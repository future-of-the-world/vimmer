// Runs the JavaScript test suite three times. The default run covers every
// test file with the bundled config raised to the live protocol version; then
// the files that create sandbox chains run again under the actual testnet and
// mainnet configurations. The exit status is non-zero if any run fails.
//
//   node suite.mjs            all three runs
//   node suite.mjs --list     print the runs without executing them
import { spawnSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chainConfig, chainConfigs } from './sim/chain.mjs';
import { economicConfig } from './sim/network-fees.mjs';

const here = dirname(fileURLToPath(import.meta.url));
// Tests sit beside their module in any folder of the package.
const files = readdirSync(here, { recursive: true })
  .map(f => relative(here, join(here, f)).split('\\').join('/'))
  .filter(f => f.endsWith('.test.mjs') && !f.startsWith('node_modules/'))
  .sort();
// The simulation file already runs both live networks itself and its other
// scenarios assume mainnet limits, so it takes part in the default run only.
const chainFiles = files.filter(
  f => f !== 'sim/mint-simulation.test.mjs' && /createChain\(/.test(readFileSync(join(here, f), 'utf8')),
);

const runs = chainConfigs.map(name => {
  const e = economicConfig(chainConfig(name));
  return {
    name,
    env: { ...process.env, VIMMER_TON_CONFIG: name },
    files: name === 'bundled' ? files : chainFiles,
    title: `${name}: global v${e.global.version}, block gas soft ${e.block.gas.soft}, storage cell ${e.storage.at(-1).cell}/s`,
  };
});

if (process.argv.includes('--list')) {
  for (const r of runs) console.log(`${r.title}\n  ${r.files.join(' ')}`);
  process.exit(0);
}
let failed = 0;
for (const r of runs) {
  console.log(`\n==== VIMMER_TON_CONFIG=${r.title} (${r.files.length} files) ====`);
  const status =
    spawnSync(process.execPath, ['--test', ...r.files], { cwd: here, stdio: 'inherit', env: r.env }).status ?? 1;
  if (status !== 0) failed++;
  console.log(`==== ${r.name}: ${status === 0 ? 'passed' : 'FAILED'} ====`);
}
process.exit(failed ? 1 : 0);
