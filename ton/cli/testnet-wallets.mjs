import { existsSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const help = `Usage: bin/ton-testnet-wallets setup|user
  setup   Generate distinct Admin and Treasury wallets for deployment
  user    Generate one ordinary Testnet wallet (run again for more users)

Prints public Testnet addresses; saves private TON recovery phrases in a
new private directory under your home directory. Import into Tonkeeper
on Testnet as Wallet V4R2. No funding, activation, or transactions.
Install pinned dependencies first: npm ci --prefix ton`;

function privateHome() {
  const home = realpathSync(homedir());
  const repo = realpathSync(fileURLToPath(new URL('../../', import.meta.url)));
  const fromRepo = relative(repo, home);
  if (!fromRepo || (fromRepo !== '..' && !fromRepo.startsWith(`..${sep}`))) {
    throw new Error('Your home directory must be outside the repository');
  }
  for (let dir = home; ; dir = dirname(dir)) {
    if (existsSync(join(dir, '.git'))) throw new Error('Your home directory must be outside any Git checkout');
    if (dir === dirname(dir)) return home;
  }
}

async function generate(roles) {
  const home = privateHome();
  const [{ mnemonicNew, mnemonicToPrivateKey }, { testnetWalletAddress }] = await Promise.all([
    import('@ton/crypto'),
    import('../protocol/wallet-v4r2.mjs'),
  ]);
  const wallets = [];
  for (const role of roles) {
    const words = await mnemonicNew(24);
    const { publicKey } = await mnemonicToPrivateKey(words);
    wallets.push({ role, phrase: words.join(' '), address: testnetWalletAddress(publicKey) });
  }

  process.umask(0o077);
  const dir = mkdtempSync(join(home, '.vimmer-testnet-wallets.'));
  try {
    for (const { role, phrase } of wallets) {
      writeFileSync(join(dir, `${role}.phrase`), `${phrase}\n`, { flag: 'wx', mode: 0o600 });
    }
  } catch (error) {
    rmSync(dir, { recursive: true, force: true });
    throw error;
  }
  for (const { role, address } of wallets) console.log(`${role}: ${address}`);
  console.error(`Private recovery phrase files: ${dir}`);
}

const args = process.argv.slice(2);
if (!args.length || (args.length === 1 && ['--help', '-h'].includes(args[0]))) {
  console.log(help);
} else if (args.length !== 1 || !['setup', 'user'].includes(args[0])) {
  console.error(help);
  process.exitCode = 2;
} else {
  try {
    await generate(args[0] === 'setup' ? ['Admin', 'Treasury'] : ['User']);
  } catch (error) {
    console.error(
      error.code === 'ERR_MODULE_NOT_FOUND' ? 'Install pinned dependencies: npm ci --prefix ton' : error.message,
    );
    process.exitCode = 1;
  }
}
