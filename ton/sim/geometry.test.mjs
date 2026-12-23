// Differential check of the Rust reference against the core Validator on random
// stroke geometry. The Vimmerscript fuzz in sandbox.test.mjs only reaches
// axis-aligned ink; crates/vimmer-script/examples/geometry.rs generates the rest
// next to the reference implementation and prints one drawing per line.
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { createChain } from './chain.mjs';
import { coreOracle } from './core-oracle.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';

const engine = canvasEngine();
const setup = async () => {
  const chain = await createChain();
  chain.now = 1800000000;
  const [admin,alice] = await Promise.all(['admin','alice'].map(name=>chain.treasury(name)));
  return {chain,admin,alice,snapshot:chain.snapshot()};
};

// `<verdict><TAB><family><TAB><hex>`: the reference's verdict for each drawing.
function corpus(seed,cases) {
  const root = fileURLToPath(new URL('../../',import.meta.url));
  const out = execFileSync('cargo',['run','--locked','--quiet','--release','-p','vimmer-script','--example','geometry','--',
    String(seed),String(cases)],{cwd:root,encoding:'utf8',maxBuffer:64<<20});
  return out.split('\n').filter(Boolean).map(line=>{
    const [verdict,family,hex] = line.split('\t');
    return {ok:verdict==='ok',family,bytes:Buffer.from(hex,'hex')};
  });
}

test('seeded differential fuzz: WASM reference vs TVM on random stroke geometry', async t => {
  const seed = 0x564d41;
  const {chain,admin,alice,snapshot} = await setup();
  const oracle = await coreOracle({chain,snapshot,admin,alice,engine});
  let accepted = 0, rejected = 0;
  for (const {ok,family,bytes} of corpus(seed,60)) {
    const label = `seed=${seed} ${family} ${bytes.toString('hex')}`;
    const code = await oracle(bytes,label,ok);
    if (ok) {
      assert.equal(code,0,label);
      accepted++;
      continue;
    }
    // Malformed bytes end as BAD_VMA. A large file may instead exhaust its
    // attached budget across many checkpoint rounds before that verdict.
    assert.ok(code === 410 || (code === 412 && bytes.length > 4096),`${label}: code ${code}`);
    rejected++;
  }
  assert(accepted >= 100 && rejected >= 300,`${accepted} accepted, ${rejected} rejected`);
  t.diagnostic(`seed 0x${seed.toString(16)}: ${accepted} accepted, ${rejected} rejected, no disagreements`);
});
