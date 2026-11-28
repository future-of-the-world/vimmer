# Does geometry affect the cost of minting the same number of VMA bytes?

Yes. In this controlled local experiment the horizontal-line fixture cost **0.561516671 Gram more in network fees** than the all-dot fixture, despite identical input size, stroke count, cell boundaries, and transaction count.

## Reproduce

From the repository root, with Node/npm, Rust (including `wasm32-unknown-unknown`), and the project's matching `wasm-bindgen` CLI installed:

```sh
npm --prefix ton ci
npm --prefix ton test -- --test-name-pattern='full-mint cost ledger'
```

Read the `controlled/dots`, `controlled/lines`, and `controlled/mixed` diagnostics in `ton/sandbox.test.mjs`. Use `npm --prefix ton test` to include all other sandbox tests. The measurements below used the locked dependencies (`@ton/sandbox` 0.45.0, `@ton/core` 0.63.1, `@ton/tolk-js` 1.5.0), Node 26.12.0 and sandbox default chain configuration. Contract sources were unchanged from `a4737f6`.

## Controls and fixtures

- Restore the same snapshot for each mint: empty collection, same funded payer, 0.2 Gram initial collection funding, time fixed at Unix `1800000000`. Deployment of the collection is excluded. Each wallet mint attaches 6 Gram; that allowance is **not** the cost.
- All three fixtures contain 1,024 sorted VMA records in 8,192 bytes packed into 66 cells (65 chunks of 125 bytes plus 67 bytes). Each is validated by Rust/WASM and minted through the actual sandbox contracts, with 24 records per validation batch. The test verifies item ownership and stored payload.
- The first record starts at `(0,0)` in half-cells. The next 1,023 starts each advance `2^21` in X; Y advances `2^21` for the first delta and `2^13` thereafter. Only the one-byte opcode differs: **dots** use zero throughout; **lines** use a one-half-cell horizontal segment throughout; **mixed** alternates line, dot (512 of each). Every line is on a distinct row. This layout deliberately controls encoding widths; it does not model a typical portrait.

## Results

| Fixture | Collection mint/validation gas | Transactions | Network fees (Gram) | Refunds received (Gram) | Net wallet debit (Gram) |
|---|---:|---:|---:|---:|---:|
| Dots | 12,499,406 | 48 | 1.058439508 | 3.921735899 | 2.088230707 |
| Lines | 15,419,818 | 48 | 1.619956179 | 3.360219228 | 2.649747378 |
| Mixed | 13,954,012 | 48 | 1.340167103 | 3.640008304 | 2.369958302 |

Gas is the sum for collection transactions handling the mint and its validation continuations, not the wallet, item or acknowledgment. Network fees cover the **whole mint**: measured payer balance decrease minus the collection's 1 Gram mint price and the new item's 0.029791199 Gram balance. The latter is retained funding, not a network fee. Wallet debit includes wallet-side costs, so subtracting refunds from the message attachment alone is not an exact balance calculation.

## Interpretation

A dot checks four possible supporting lines but does not add a line endpoint. Here the all-dot fixture checks an empty index. The line fixture writes a new endpoint key for every record; the mixed fixture builds a smaller index and tests dots against it. Checkpoints carry that index between batches. Both execution and message forwarding contribute to full-mint fees; this experiment does not separately attribute the difference to individual operations.

Equal bytes do **not** imply equal fees. These are three measured geometries under a pinned sandbox configuration, not worst-case bounds, testnet quotes, or a per-byte tariff. Record ordering, supporting-line reuse, live registry state, storage rent, and chain fees can differ. Estimate a real user's fee by simulating their actual VMA against the intended chain state.
