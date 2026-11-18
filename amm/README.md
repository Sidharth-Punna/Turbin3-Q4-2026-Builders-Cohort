# amm

A constant product AMM (x × y = k) on Solana, written with Anchor and tested with LiteSVM. It started from the class code-along, [ShrinathNR/amm_q2_26](https://github.com/ShrinathNR/amm_q2_26).

Assignment: write the AMM, add fees and a treasury account, and write tests covering every instruction.

## Instructions

### `initialize(seed, fee, protocol_fee, authority)`

Creates a pool for two tokens, X and Y. It makes the config, the LP mint, two vaults that hold the pool's X and Y, and the treasury with its own X and Y accounts. Fees are in basis points. It rejects total fees of 100% or more, and a protocol fee with no authority, because nobody could ever collect it.

### `deposit(amount, max_x, max_y)`

Adds X and Y to the pool and mints `amount` LP tokens to you. The first deposit sets the price. After that you pay at the pool's current ratio, and `max_x` / `max_y` make sure you never pay more than you expected.

### `withdraw(amount, min_x, min_y)`

Burns `amount` LP tokens and gives you your share of both vaults. `min_x` / `min_y` make sure you never get less than you expected.

### `swap(is_x, amount_in, min_amount_out)`

Swaps X for Y (`is_x = true`) or Y for X. Both fees come off the input first, then the rest is priced with x × y = k. Fails if you'd get less than `min_amount_out`.

### `lock` / `unlock`

Pool authority only. `lock` pauses deposits, withdrawals and swaps, and `unlock` turns them back on.

### `collect_fees`

Pool authority only. Sends everything in the treasury to the authority's X and Y token accounts.

## Fees and treasury

Every swap pays two fees on the input:

- `fee` is for the liquidity providers. It stays in the vault, so each LP token is worth a bit more after every swap.
- `protocol_fee` goes to the treasury, and only the authority can take it out with `collect_fees`.

Example from the tests (`fee` = 30, `protocol_fee` = 10): swapping 10 X into a pool of 100 X and 200 Y sends 0.01 X to the treasury and keeps 0.03 X in the vault for LPs. The other 9.96 X buys 200 × 9.96 / (100 + 9.96) = 18.115678 Y.

| Account | Address | Holds |
| --- | --- | --- |
| Config | PDA `["config", seed]` | Mints, fees, authority, lock flag, bumps |
| LP mint | PDA `["lp", config]` | LP tokens, minted and burned by the config |
| Vault X / Y | Token accounts owned by the config | The pool's reserves |
| Treasury | PDA `["treasury", config]` | Nothing. It only owns the treasury token accounts |
| Treasury X / Y | Token accounts owned by the treasury | Protocol fees |

The treasury is its own PDA, so protocol fees never mix with the LPs' reserves.

## Changes from the starter

- I replaced the `constant-product-curve` crate with my own math in [`math.rs`](programs/amm-video/src/math.rs), because the crate charged no fee on Y → X swaps. Every division rounds in the pool's favour, so k never goes down.
- I added the treasury, `lock` / `unlock` and `collect_fees`, and made `swap` respect the lock.

## Tests

40 LiteSVM tests in [`tests/cases`](programs/amm-video/tests/cases), one file per instruction, plus 5 unit tests for the math:

- `initialize.rs` (7): every account and config field, fee limits, protocol fee without an authority, the same mint twice, reusing a seed
- `deposit.rs` (6): first deposit sets the price, later deposits follow the ratio, rounding, slippage, zero amount
- `withdraw.rs` (7): proportional share, withdrawing everything, LPs keep the LP fee, slippage, more LP than you hold
- `swap.rs` (10): exact output and fees both ways, k never goes down, slippage, zero in or out, empty pool, fee can't be sent to a fake treasury
- `lock.rs` (5): lock and unlock, a locked pool blocks deposit, withdraw and swap, only the authority can lock
- `collect_fees.rs` (5): collects both sides, vaults untouched, only the authority, empty treasury

![cargo test: all tests passing](docs/tests.png)

## Running it

Needs Rust 1.89, the Solana CLI and Anchor 1.1.2.

```bash
anchor build
cargo test
```

The tests load the program from `target/deploy`, so build first.

Program ID: `GE5UCu7By6qzyeQrNRAGqzZvmiCusG7Vq9A5Ukf4MUxJ`. The keypair isn't committed, so on a fresh clone run `anchor keys sync` after the first `anchor build`, then build again.
