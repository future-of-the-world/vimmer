// Differential check of the Rust reference against the drawing Validator on random
// stroke geometry. The Vimmerscript fuzz in sandbox.test.mjs only reaches
// axis-aligned ink; crates/vimmer-script/examples/geometry.rs generates the rest
// next to the reference implementation and prints one drawing per line.
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { createChain } from './chain.mjs';
import { beginCell } from '@ton/core';
import { canvasBudget, contentTree, validationAllowance } from '../protocol/drawing-validator.mjs';
import { checkDrawing, deployDrawingValidator, fingerprint, validatorOracle } from './validator-oracle.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';

const engine = canvasEngine();
const setup = async () => {
  const chain = await createChain();
  chain.now = 1800000000;
  const [admin, alice] = await Promise.all(['admin', 'alice'].map(name => chain.treasury(name)));
  return { chain, admin, alice, snapshot: chain.snapshot() };
};

test('geometry ID is independent of tail size, layout and transaction boundaries', async () => {
  const { chain, admin, alice } = await setup();
  const validator = await deployDrawingValidator(chain, admin);
  const dot = Buffer.from('564d4101e0', 'hex');
  const dots = n => Buffer.concat([dot, Buffer.alloc(n - 1, 16)]);
  for (const count of [...Array.from({ length: 13 }, (_, i) => i + 1), 1800, 32768]) {
    const bytes = dots(count);
    const work = engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes);
    const id = BigInt('0x' + Buffer.from(engine.drawing_id(bytes)).toString('hex'));
    if (count === 1) assert.equal(id, 0xb1514998da2f2cc03a07d778c48309d6aa09a44b3ffcef24f9b26e2ba505d77fn);
    for (const width of count === 1800 ? [127, 1016, 4064] : [4064]) {
      const tree = contentTree(bytes, width);
      const check = key =>
        checkDrawing(
          alice,
          validator,
          beginCell()
            .storeRef(beginCell().storeStringTail('Probe'))
            .storeRef(beginCell().storeUint(key, 256).storeRef(tree))
            .endCell(),
          validationAllowance(engine.validator_plan, bytes, work),
        );
      const { code, issue } = await check(id);
      assert.equal(code, 0);
      const result = issue.beginParse().skip(96);
      assert.equal(result.loadUintBig(256), id);
      assert(result.loadRef().beginParse().skip(32).loadBuffer(32).equals(tree.hash()));
      assert(result.loadRef().equals(tree));
      if (count === 1800) {
        for (const wrong of [fingerprint(bytes), id ^ 1n]) {
          assert.deepEqual(await check(wrong), { code: 410, issue: null });
        }
      }
    }
  }
});

// `<verdict><TAB><family><TAB><hex>`: the reference's verdict for each drawing.
function corpus(seed, cases) {
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const out = execFileSync(
    'cargo',
    [
      'run',
      '--locked',
      '--quiet',
      '--release',
      '-p',
      'vimmer-script',
      '--example',
      'geometry',
      '--',
      String(seed),
      String(cases),
    ],
    { cwd: root, encoding: 'utf8', maxBuffer: 64 << 20 },
  );
  return out
    .split('\n')
    .filter(Boolean)
    .map(line => {
      const [verdict, family, hex] = line.split('\t');
      return { ok: verdict === 'ok', family, bytes: Buffer.from(hex, 'hex') };
    });
}

test('seeded differential fuzz: WASM reference vs TVM on random stroke geometry', async t => {
  const seed = 0x564d41;
  const { chain, admin, alice, snapshot } = await setup();
  const oracle = await validatorOracle({ chain, snapshot, admin, alice, engine });
  let accepted = 0,
    rejected = 0;
  for (const { ok, family, bytes } of corpus(seed, 60)) {
    const label = `seed=${seed} ${family} ${bytes.toString('hex')}`;
    const code = await oracle(bytes, label, ok);
    if (ok) {
      assert.equal(code, 0, label);
      accepted++;
      continue;
    }
    // Malformed bytes end as BAD_VMA. A large file may instead exhaust its
    // attached budget across many checkpoint rounds before that verdict.
    assert.ok(code === 410 || (code === 412 && bytes.length > 4096), `${label}: code ${code}`);
    rejected++;
  }
  assert(accepted >= 100 && rejected >= 300, `${accepted} accepted, ${rejected} rejected`);
  t.diagnostic(`seed 0x${seed.toString(16)}: ${accepted} accepted, ${rejected} rejected, no disagreements`);
});
