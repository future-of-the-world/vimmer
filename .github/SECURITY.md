# Security policy

## Supported versions

Only the latest `master` receives fixes. There are no release branches.

## Reporting a vulnerability

Please don't open a public issue. Use GitHub's private vulnerability
reporting (Security tab → Report a vulnerability) or write to
[noreply@vimmer.fun](mailto:noreply@vimmer.fun).

## Scope

Of particular interest:

- `crates/vimmer-wallet/src` and `src/cli/wallet.rs`: mnemonic and key handling,
  storage encryption and signing.
- `ton/contracts` and `ton/*.mjs`: minting, collection state, indexing and the
  D1-backed Workers.
- `src/cli/serve.rs`: the `vimmer serve` HTTP server.

Drawings and Vimmerscript are plain text, so parser bugs in
`crates/vimmer-script` matter only if they crash or hang the CLI or the site.
