# AMM

A constant product (x × y = k) automated market maker on Solana, built with Anchor 1.0. Started from the class code-along ([ShrinathNR/amm_q2_26](https://github.com/ShrinathNR/amm_q2_26)).

Assignment:

1. Write the AMM program.
2. Add fees and a treasury account.
3. Write tests covering all the instructions.

## Instructions

| Instruction | Signer | What it does |
| --- | --- | --- |
| `initialize(seed, fee, protocol_fee, authority)` | anyone | Creates the config, the LP mint, the two vaults, and the treasury with its two token accounts. |
| `deposit(amount, max_x, max_y)` | liquidity provider | Adds X and Y at the pool's ratio and mints `amount` LP tokens. The first deposit sets the price. |
| `withdraw(amount, min_x, min_y)` | liquidity provider | Burns LP tokens and returns the matching share of both vaults. |
| `swap(is_x, amount_in, min_amount_out)` | trader | Swaps X for Y (`is_x = true`) or Y for X, after taking both fees. |
| `lock` / `unlock` | pool authority | Stops or resumes deposits, withdrawals and swaps. |
| `collect_fees` | pool authority | Moves everything in the treasury to the authority's token accounts. |

## Fees and treasury

Every swap pays two fees, both in basis points of the input:

- **`fee`** is for the liquidity providers. It stays in the vault, so k grows and every LP token is worth more.
- **`protocol_fee`** is for the protocol. It goes to the treasury, and only the pool authority can collect it.

Example with the test settings (`fee` = 30, `protocol_fee` = 10) when swapping 10 X into a pool of 100 X and 200 Y:

| Part of the 10 X | Goes to |
| --- | --- |
| 0.01 X (0.10%) | Treasury |
| 0.03 X (0.30%) | Vault, for LPs |
| 9.96 X | Vault, and sets the price: 200 × 9.96 / (100 + 9.96) = **18.115678 Y** out |

`initialize` rejects a total fee of 100% or more. It also rejects a protocol fee on a pool without an authority, because nobody could ever collect it.

## Accounts

| Account | Address | Holds |
| --- | --- | --- |
| Config | PDA `["config", seed]` | Mints, fees, authority, lock flag, bumps |
| LP mint | PDA `["lp", config]` | LP tokens, minted and burned by the config |
| Vault X / Y | Associated token accounts of the config | Pool reserves |
| Treasury | PDA `["treasury", config]` | No data. Only owns the treasury token accounts |
| Treasury X / Y | Associated token accounts of the treasury | Protocol fees |

The treasury has its own PDA so protocol fees never mix with the LP reserves. Deposits and withdrawals never touch it.

## Changes from the starter

- **Own swap math.** The starter used the `constant-product-curve` crate. Its `swap` charges no fee on Y → X swaps, because it computes the output from the full input instead of the input after fees. The math is now in [`src/math.rs`](programs/amm-video/src/math.rs), and every division rounds in the pool's favour: deposits round up, withdrawals and swap outputs round down, so k never decreases.
- **Swap checks the lock.** The starter's swap ignored `locked`.
- **`lock` and `unlock`.** The config already had `authority` and `locked` fields, but no instruction used them.
- **Missing token accounts are created** on swap (the output token) and withdraw.
- **Errors instead of panics.** The starter called `.unwrap()` on the curve results.

## Tests

40 LiteSVM integration tests in [`programs/amm-video/tests/cases`](programs/amm-video/tests/cases), plus 5 unit tests for the math:

| File | Tests | Covers |
| --- | --- | --- |
| `initialize.rs` | 7 | All accounts and config fields; fee limits; protocol fee without an authority; same mint twice; seed reuse; separate pools per seed |
| `deposit.rs` | 6 | First deposit sets the price; later deposits follow the ratio; rounding up; slippage; zero amount; one-sided first deposit |
| `withdraw.rs` | 7 | Proportional share; full withdrawal and a fresh start; LPs keep the LP fee; creates missing token accounts; slippage; more LP than held; zero amount |
| `swap.rs` | 10 | Exact output and fees in both directions; zero protocol fee; k never decreases; creates the output account; slippage; zero output; zero input; empty pool; fee cannot be redirected to a fake treasury |
| `lock.rs` | 5 | Lock and unlock; a locked pool blocks deposit, withdraw and swap; only the authority can lock or unlock; pools without an authority |
| `collect_fees.rs` | 5 | Collects both sides and creates the authority's accounts; one side only; vaults untouched; only the authority; empty treasury |

Expected amounts in the tests were worked out separately, not copied from the program's output. As a check, removing the LP fee from the program makes the 6 tests that check exact swap amounts fail, and the rest still pass.

### Run

```bash
anchor build
```

```bash
cargo test
```

The tests load the program from `target/deploy/amm_video.so`, so run `anchor build` first. Use `anchor build` rather than plain `cargo build-sbf`: a plain `cargo build-sbf` binary crashed when loaded in LiteSVM.

```
running 6 tests
test result: ok. 6 passed; 0 failed

running 40 tests
test result: ok. 40 passed; 0 failed
```

(The unit test count includes Anchor's generated `test_id`.)

### Deploying

`anchor build` warns that the program ID in `target/deploy/amm_video-keypair.json` differs from `declare_id!`. The tests don't care, but before deploying, run `anchor keys sync` so the two match.
