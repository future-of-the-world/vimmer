// The Validator must classify every truncated stream as malformed bytes. A
// raw TVM exit code would otherwise reach the Controller's Decision.
import test from 'node:test';
import assert from 'node:assert/strict';
import { beginCell, toNano } from '@ton/core';
import { createChain } from './chain.mjs';
import { checkDrawing, deployDrawingValidator, fingerprint } from './validator-oracle.mjs';

test('a truncated vector prefix is malformed bytes, never a cell underflow', async () => {
  const chain = await createChain();
  chain.now = 1800000000;
  const [admin, alice] = await Promise.all(['admin', 'alice'].map(name => chain.treasury(name)));
  const validator = await deployDrawingValidator(chain, admin);
  const snake = bytes => {
    let tail;
    for (let at = Math.floor((bytes.length - 1) / 127) * 127; at >= 0; at -= 127) {
      const cell = beginCell().storeBuffer(bytes.subarray(at, at + 127));
      if (tail) cell.storeRef(tail);
      tail = cell.endCell();
    }
    return tail;
  };
  const draft = (bytes, content) =>
    beginCell()
      .storeRef(beginCell().storeStringTail('Check').endCell())
      .storeRef(beginCell().storeUint(fingerprint(bytes), 256).storeRef(content).endCell())
      .endCell();
  // Fifty-two complete 18-bit vector groups fill the first 127-byte cell;
  // the next group continues into a cell that holds one byte.
  const groups = (0x8011).toString(2).padStart(18, '0').repeat(52);
  const first = Buffer.concat([
    Buffer.from('564d4101fec006032984', 'hex'),
    Buffer.from(groups.match(/.{8}/g).map(bits => parseInt(bits, 2))),
  ]);
  assert.equal(first.length, 127);
  const split = Buffer.concat([first, Buffer.from([0x20])]);
  const branch = beginCell()
    .storeRef(snake(first))
    .storeRef(snake(Buffer.from([0x20])))
    .endCell();
  const one = Buffer.from('56', 'hex'),
    widths = Buffer.from('564d4101fe39', 'hex');
  for (const [bytes, content] of [
    [one, snake(one)],
    [widths, snake(widths)],
    [split, snake(split)],
    [split, branch],
  ]) {
    const { code, issue } = await checkDrawing(alice, validator, draft(bytes, content), toNano('5'));
    assert.equal(code, 410, `${bytes.length} bytes: code ${code}`);
    assert.equal(issue, null);
  }
});
