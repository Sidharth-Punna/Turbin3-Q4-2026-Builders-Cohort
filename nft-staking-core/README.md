# nft-staking-core

Non-custodial staking for Metaplex Core NFTs, written with Anchor and tested against surfpool. The stake is recorded on the NFT itself with the Attributes plugin and the NFT is locked with FreezeDelegate, so there are no stake accounts.

Assignment (Week 5, Task 1: Core plugins): let users claim rewards without unstaking, let them burn a staked NFT for a one-time bonus through a BurnDelegate, and keep a `total_staked` count as an Attribute on the collection.

| Task | Where |
| --- | --- |
| 1. `claim_rewards`: mint rewards, the NFT stays staked and frozen | [Claiming without unstaking](#claiming-without-unstaking-task-1) |
| 2. `burn_staked_nft`: burn the NFT through a BurnDelegate for a bonus | [Burn to earn](#burn-to-earn-task-2) |
| 3. `total_staked` Attribute on the collection, +1 on stake, -1 on unstake | [Collection stats](#collection-stats-task-3) |

## How it works

The update authority of the collection is a PDA, `["update_authority", collection]`, so only this program can change the collection and the plugins it controls on each NFT.

A staked NFT carries three plugins:

| Plugin | Managed by | Authority | What it's for |
| --- | --- | --- | --- |
| Attributes | update authority | the PDA | The stake: `staked`, `staked_at`, `last_claimed_at` |
| FreezeDelegate | owner | the PDA | Frozen while staked, so it can't be transferred |
| BurnDelegate | owner | the PDA | Lets `burn_staked_nft` burn it. Only there while staked |

| Attribute | `stake` sets it to | Then |
| --- | --- | --- |
| `staked` | `"true"` | `unstake` sets `"false"` |
| `staked_at` | now | The freeze period counts from here. `unstake` sets `"0"` |
| `last_claimed_at` | now | Rewards count from here. `claim_rewards` moves it forward, `unstake` sets `"0"` |

The `Config` PDA, `["config", collection]`, holds `points_per_stake` (reward tokens per whole day, in base units of a 6 decimal mint) and `freeze_period` (days before an NFT can leave). It is also the mint authority of the rewards mint, `["rewards", config]`.

## Instructions

| Instruction | What it does |
| --- | --- |
| `create_collection` | Creates the Core collection with the PDA as update authority and `total_staked = 0` |
| `mint_nft` | Mints a Core NFT into the collection |
| `initialize_config` | Creates the config and the rewards mint for a collection |
| `stake` | Sets the attributes, adds the BurnDelegate, freezes the NFT, `total_staked` + 1 |
| `claim_rewards` | Mints the rewards earned so far. The NFT stays staked and frozen |
| `unstake` | After the freeze period: mints the unclaimed rewards, resets the attributes, thaws, removes the BurnDelegate, `total_staked` - 1 |
| `burn_staked_nft` | After the freeze period: thaws and burns the NFT, mints the unclaimed rewards plus a bonus, `total_staked` - 1 |

## Claiming without unstaking (task 1)

[`claim_rewards`](programs/nft-staking-core/src/instructions/claim_rewards.rs) pays `points_per_stake` for every whole day since `last_claimed_at`. It only updates the Attributes plugin. `staked` stays `"true"` and the FreezeDelegate stays frozen, and the tests check both after a claim.

- It moves `last_claimed_at` forward by the days it paid, not to the current time, so the part of a day already earned isn't lost. In the tests a claim at 8.5 days pays 8 days, and the unstake at 10.2 days pays 2. Resetting to the current time would pay only 1.
- The freeze period counts from `staked_at`, which a claim doesn't touch, so claiming doesn't restart the lock.
- Claiming has no freeze period. Before a whole day has passed it fails with `NothingToClaim`.
- `unstake` now pays only the days since the last claim, so nothing is paid twice.

## Burn to earn (task 2)

BurnDelegate is an owner-managed plugin, so the program can't add it on its own. `stake` adds it in the same transaction the owner signs, with the PDA as its authority. If the NFT already has a BurnDelegate that someone else holds, `stake` fails with `BurnDelegateTaken`, because that holder could burn a staked NFT and leave `total_staked` wrong.

[`burn_staked_nft`](programs/nft-staking-core/src/instructions/burn_staked_nft.rs):

1. Checks the NFT is staked and the freeze period has passed. Burning ends the stake, so it follows the same rule as `unstake`.
2. Thaws the NFT. A frozen asset can't be burned, even by its burn delegate. I checked by removing this step: Core rejects the burn in `freeze_delegate.rs`.
3. Burns it with `BurnV1`, signed by the PDA as the BurnDelegate.
4. Lowers `total_staked` and mints the unclaimed days plus `BURN_BONUS_DAYS` (100) days of rewards to the user's ATA.

Core leaves a burned asset as a single zero byte, and the collection's `current_size` drops by one. The tests check both.

`unstake` removes the BurnDelegate again, signed by the owner, so the program can burn an NFT only while it is staked.

## Collection stats (task 3)

`create_collection` creates the collection with an Attributes plugin holding `total_staked = "0"`, with the PDA as its authority. [`adjust_total_staked`](programs/nft-staking-core/src/utils.rs) changes it with `UpdateCollectionPluginV1`, signed by the PDA, and keeps any other collection attributes:

- `stake`: + 1
- `unstake`: - 1
- `burn_staked_nft`: - 1, since a burned NFT is no longer staked

If a collection has no `total_staked` yet, `stake` adds the plugin. The decrement stops at zero, so a count that was never set can't block an unstake.

## Other changes

- The ownership and collection checks, the attribute helpers and the reward minting are shared in [`utils.rs`](programs/nft-staking-core/src/utils.rs).
- `stake` keeps any other attributes already on the NFT.
- The tests move the clock relative to the chain's own time instead of `Date.now()`, so they can run again on the same surfpool.

Note: `mint_nft` lets anyone mint into the collection, so anyone can mint, stake, wait out the freeze period and burn for the bonus. The freeze period limits how fast, not how many. A real deployment would gate minting.

## Tests

16 tests in [`tests/nft-staking-core.ts`](tests/nft-staking-core.ts). They read the NFT and the collection back after each step and check the attributes, the plugins, the reward balance and `total_staked`:

- Setup: create the collection (`total_staked` is 0), mint two NFTs, initialize the config
- Stake: both NFTs are frozen, carry a BurnDelegate held by the PDA, and `total_staked` goes to 1 and 2. Staking twice fails
- Claim: fails before a whole day, pays 8 days at day 8.5 with the NFT still staked and frozen, fails again on the same day, fails for an unstaked NFT
- Unstake: fails before the freeze period, pays only the 2 days since the claim, thaws, removes the BurnDelegate, `total_staked` goes to 1
- Burn: fails for an unstaked NFT and before the freeze period, pays 10 days plus 100 bonus days, the asset is burned, `total_staked` goes to 0
- Stake again: the attributes and the BurnDelegate come back

![anchor test: all tests passing](docs/tests.png)

## Running it

Needs Rust 1.89, the Solana CLI, Anchor 1.1.2, surfpool and yarn.

```bash
yarn install
surfpool start --no-tui -y
```

Then, in another terminal:

```bash
anchor test --skip-local-validator
```

Plain `anchor test` doesn't work with this setup: the surfpool it starts doesn't deploy the program. The tests use surfpool's `surfnet_timeTravel` to move the clock forward.

Program ID: `7puvBVcvdUkzRrEaLvsfoYQ1toh8Qzap55GUCLSny2q2`. The keypair isn't committed, so on a fresh clone run `anchor keys sync` after the first `anchor build`, then build again.
