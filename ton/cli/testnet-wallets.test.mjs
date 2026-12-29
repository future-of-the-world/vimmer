import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Address } from '@ton/core';
import { mnemonicToPrivateKey, mnemonicValidate } from '@ton/crypto';
import { testnetWalletAddress } from '../protocol/wallet-v4r2.mjs';

const command = fileURLToPath(new URL('../../bin/ton-testnet-wallets', import.meta.url));
const run = (home, ...args) =>
  spawnSync(command, args, {
    cwd: tmpdir(),
    env: { ...process.env, HOME: home },
    encoding: 'utf8',
  });

test('derives the canonical V4R2 address (official @ton/ton fixture)', () => {
  assert.equal(testnetWalletAddress(Buffer.alloc(32)), '0QDwxMHGmoIn936giNrdit8UYQyN42F3lBHFxDxFqic35tmF');
});

test('setup and user write separate private wallets without printing their phrases', async t => {
  const home = mkdtempSync(join(tmpdir(), 'vimmer-wallet-cli-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  assert.equal(run(home, '--help').status, 0);
  assert.equal(run(home, 'setup', 'unexpected').status, 2);
  assert.deepEqual(readdirSync(home), []);
  assert.equal(run(fileURLToPath(new URL('../', import.meta.url)), 'user').status, 1);

  const paths = new Set(),
    addresses = new Set();
  for (const [mode, roles] of [
    ['setup', ['Admin', 'Treasury']],
    ['user', ['User']],
    ['user', ['User']],
  ]) {
    const result = run(home, mode);
    assert.equal(result.status, 0, result.stderr);
    const dir = result.stderr.trim().match(/^Private recovery phrase files: (.+)$/)?.[1];
    assert(dir?.startsWith(`${realpathSync(home)}/`) && !paths.has(dir));
    paths.add(dir);
    assert.equal(statSync(dir).mode & 0o777, 0o700);
    assert.deepEqual(readdirSync(dir).sort(), roles.map(role => `${role}.phrase`).sort());

    const lines = result.stdout.trim().split('\n');
    assert.equal(lines.length, roles.length);
    for (const [index, role] of roles.entries()) {
      const address = lines[index].match(new RegExp(`^${role}: ([A-Za-z0-9_-]{48})$`))?.[1];
      assert(address && !addresses.has(address));
      addresses.add(address);
      assert(Address.parseFriendly(address).isTestOnly);
      const path = join(dir, `${role}.phrase`);
      assert.equal(statSync(path).mode & 0o777, 0o600);
      const words = readFileSync(path, 'utf8').trim().split(' ');
      assert.equal(words.length, 24);
      assert(await mnemonicValidate(words));
      const { publicKey } = await mnemonicToPrivateKey(words);
      assert.equal(address, testnetWalletAddress(publicKey));
    }
  }
});
