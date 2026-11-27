# token-22-ct

A remittance stablecoin built from Token-2022 extensions, tested with LiteSVM.

Assignment: issue a stablecoin that charges a fee on every transfer, keeps new accounts frozen until KYC clears, carries its own metadata and can be closed. Then re-issue it with confidential transfers and a seizure authority, and work out where those two requirements collide.

The code is a Rust client library, [`stablecoin`](stablecoin/src), that builds the instructions and reads the state, plus one on-chain program for the extension.

| Task | Where |
| --- | --- |
| 1. Mint with TransferFeeConfig, MetadataPointer, DefaultAccountState (frozen) and MintCloseAuthority | [The mint](#the-mint-task-1) |
| 2. Transfer with `transfer_checked_with_fee`, fee from `calculate_epoch_fee` | [Transfers](#transfers-task-2) |
| 3. Read mint and account state through `StateWithExtensions` | [Reading state](#reading-state-task-3) |
| 4. Thaw one account after KYC | [KYC](#kyc-task-4) |
| 5. Re-issue the mint with PermanentDelegate and confidential transfers under manual approval | [The re-issued mint](#the-re-issued-mint-task-5) |
| 6. Confidential lifecycle: configure, deposit, apply pending balance, transfer, withdraw | [The confidential lifecycle](#the-confidential-lifecycle-task-6) |
| Written finding: a sanctioned user moves into the confidential balance before the permanent delegate acts | [Finding](#finding-seizure-stops-at-the-public-balance) |
| Extension: an on-chain program that transfers as a delegate, with CPI Guard on | [The payment agent](#the-payment-agent-extension) |

## The mint (task 1)

[`create_mint`](stablecoin/src/mint.rs) returns seven instructions that run in one transaction:

1. `CreateAccount`, with the length from `ExtensionType::try_calculate_account_len::<Mint>` for the four extensions
2. `InitializeTransferFeeConfig`
3. `MetadataPointer` `Initialize`, pointing at the mint itself
4. `InitializeDefaultAccountState`, frozen
5. `InitializeMintCloseAuthority`
6. `InitializeMint2`
7. Token metadata `Initialize`, which writes the name, symbol and URI onto the mint

The four extension inits come before `InitializeMint2` because it rejects an account whose length doesn't match the extensions already initialized on it. A test moves it up and gets `InvalidAccountData`.

The metadata goes last because it needs the mint authority's signature. It is variable length, so `try_calculate_account_len` can't size it. Token-2022 grows the account when it writes the metadata, but it can't pay for the extra rent. So the account is allocated at the four-extension length and funded for its final length. A test checks the mint ends up holding exactly the rent-exempt minimum.

| Extension | What the issuer gets |
| --- | --- |
| TransferFeeConfig | A fee on every transfer, in basis points with a cap. One authority changes the fee, another collects it |
| MetadataPointer + metadata | Name, symbol and URI stored on the mint, so a wallet needs no off-chain registry |
| DefaultAccountState | Every new token account starts frozen until the freeze authority thaws it |
| MintCloseAuthority | The mint can be closed for its rent once the supply is zero |

## Transfers (task 2)

[`transfer_with_fee`](stablecoin/src/transfer.rs) takes the mint account as it is on chain and the current epoch, and builds a `TransferCheckedWithFee`. The fee comes from `TransferFeeConfig::calculate_epoch_fee(current_epoch, amount)`: 0.5% of the amount, rounded up to a whole base unit and capped at 5 tokens.

Why this instruction and not the other two:

- `Transfer` is rejected outright by a mint with a transfer fee (`MintRequiredForTransfer`).
- `TransferChecked` works, but the sender never says what fee they expect, so they pay whatever the mint charges when the transfer lands.
- `TransferCheckedWithFee` states the fee. If the mint charges anything else, Token-2022 fails the transfer with `FeeMismatch`.

Why the fee is recomputed for the current epoch on every call: a fee change takes effect two epochs after the issuer sets it, so the mint holds the old and the new fee side by side. A rate that was read once and cached is wrong from that epoch on. One test builds a transfer before the change applies and sends it after, and gets `FeeMismatch`.

## Reading state (task 3)

[`state.rs`](stablecoin/src/state.rs) is the only module that unpacks account data, and it only uses `StateWithExtensions`. `read_mint` and `read_token_account` return the base fields together with what the extensions hold: the fee schedule, the metadata, the default account state, the close authority, and the fee withheld on a token account.

Why not a raw unpack:

- `Mint::unpack` and `Account::unpack` reject any account that carries extensions, because the length isn't the base length.
- Unpacking only the base bytes does work, and that is the trap. It reads the balance but not the withheld fee, and it never checks the byte that says whether the account is a mint or a token account. `StateWithExtensions` checks it, so a token account can't be read as a mint.

A test scans `stablecoin/src` and fails if any file other than `state.rs` unpacks state, or if `state.rs` does it another way.

## KYC (task 4)

Every new token account starts frozen. It can't be minted to, and it can't send or receive. Once the customer passes KYC, the freeze authority signs [`thaw_after_kyc`](stablecoin/src/kyc.rs) for that one account.

Thawing an account and changing the mint's default are different instructions with different effects, and the tests keep them apart:

- `ThawAccount` changes one existing account. Other accounts stay frozen, the mint's default stays frozen, and the next new account still starts frozen.
- `UpdateDefaultAccountState` changes what future accounts start as. It doesn't thaw an account that already exists.

Only the freeze authority can thaw. The customer and the mint authority both get `OwnerMismatch`.

## The re-issued mint (task 5)

Regulators want the issuer to be able to seize funds, and users want amounts hidden. Confidential transfers can't be added to a mint that exists: a test tries it on the first mint and gets `AlreadyInUse`. So [`create_confidential_mint`](stablecoin/src/mint.rs) creates a second mint with the first mint's four extensions and three more:

| Added extension | What it does |
| --- | --- |
| PermanentDelegate | The seizure authority. It can transfer or burn the public balance of any account without the owner's signature |
| ConfidentialTransferMint | Confidential transfers, with `auto_approve_new_accounts = false`. An account can't use them until the confidential transfer authority approves it. It also holds an auditor key that can decrypt the amount of every confidential transfer |
| ConfidentialTransferFeeConfig | Token-2022 requires it on a mint that has both a transfer fee and confidential transfers. It names the key that fees on confidential transfers are encrypted to |

Two things about seizing that the tests pin down:

- A seizure is an ordinary transfer signed by the permanent delegate, so it pays the transfer fee. Seizing 1,000 tokens puts 995 in the treasury and withholds 5. Burning takes the whole balance with no fee.
- Freezing an account also stops the permanent delegate. A frozen account has to be thawed before it can be seized.

## The confidential lifecycle (task 6)

[`confidential.rs`](stablecoin/src/confidential.rs) builds every step. A confidential balance has two parts: deposits and incoming transfers land in the pending balance, and only the available balance can be spent.

| Step | Who signs | What happens |
| --- | --- | --- |
| Create the token account | Anyone | An associated token account can be created for someone else. It starts frozen |
| `configure_account` | The owner | Grows the account, stores the owner's ElGamal public key and proves the owner knows the secret key. A stranger who tries gets `OwnerMismatch` |
| `approve_account` | The confidential transfer authority | The manual approval policy from task 5. Until it lands, a deposit fails with `ConfidentialTransferAccountNotApproved` |
| `deposit` | The owner | Public balance to pending balance. The amount is public |
| `apply_pending_balance` | The owner | Pending to available |
| `transfer` | The owner | Available balance of the sender to pending balance of the recipient. The amount and the fee are encrypted |
| `apply_pending_balance` | The recipient | Needed before the recipient can spend or withdraw what they received |
| `withdraw` | The owner | Available balance to public balance. The amount is public |

The owner's keys are derived from their wallet's signature over the token account address, so the wallet is the only secret they keep.

### What a transfer takes

The mint charges a transfer fee, so a confidential transfer is a `TransferWithFee` and needs five zero-knowledge proofs. Together they show that the sender has the funds, that the amount and the fee are encrypted correctly for the recipient, the auditor and the fee collector, and that the fee is the right share of the amount.

They don't fit in one transaction, so `transfer` returns nine transactions to send in order:

1. Two that write the range proof into an SPL Record account. At 1,064 bytes, that proof doesn't fit in a transaction even on its own.
2. One that verifies the range proof from the record account. It costs about 368,000 compute units, so it raises the compute limit.
3. Four that each verify one of the other proofs.
4. The transfer, which points at the five verified proofs.
5. One that closes the six temporary accounts and returns their rent.

A withdrawal needs two proofs and four transactions.

LiteSVM doesn't enforce the 1,232-byte transaction limit, so the test harness does. The largest transaction here is 1,176 bytes.

### What the tests show

- The amount of a transfer appears in none of the nine transactions, and the auditor key from task 5 decrypts it from the transfer instruction.
- The fee is withheld on the recipient's account, encrypted to the issuer's key, and decrypts to 0.5% of the amount. Nothing is withheld in the clear.
- A deposit that hasn't been applied can't be sent, and a received transfer that hasn't been applied can't be withdrawn. In both cases the proof can't be generated, because the available balance doesn't cover the amount.
- A transfer to an account the issuer hasn't approved verifies all five proofs and then fails with `ConfidentialTransferAccountNotApproved`.
- KYC and confidential approval are separate gates. An account that is still frozen can be configured and approved, but it can't deposit until it is thawed.

### Program builds the tests use

LiteSVM 0.10 ships Token-2022 10.0.0 built without its `zk-ops` feature, so deposits, transfers and withdrawals all return `InvalidInstructionData`. The tests load a build of the same version with the feature on, and the SPL Record program next to it. Both are built from the published crates. [`stablecoin/tests/fixtures`](stablecoin/tests/fixtures) has the binaries, their hashes and the script that rebuilds them.

## Finding: seizure stops at the public balance

The question: what happens if a sanctioned user moves their balance into the confidential system before the permanent delegate acts?

The issuer can no longer seize it. The permanent delegate can move or burn only the public balance of an account. After a deposit that balance is zero, and the tokens are held as ciphertexts that only the owner's key can spend. The issuer can still freeze the account, which locks the funds where they are. It can't move them to the treasury, and nothing brings them back within reach except the owner withdrawing them.

Every claim below is a test in [`finding_seizure_gap.rs`](stablecoin/tests/finding_seizure_gap.rs).

### Why the delegate can't reach it

A token account on this mint holds two balances. The public one is the `amount` field that every ordinary Token-2022 instruction works on. The confidential one is encrypted under the owner's ElGamal key.

- `Deposit` moves tokens from the first to the second. It is one instruction with no proof, signed by the owner alone. A user who sees a sanction coming can send it faster than any compliance process can react.
- The permanent delegate is an authority for transfers and burns. Both subtract from `amount`. With `amount` at zero, both fail with `InsufficientFunds`.
- The confidential instructions don't accept the delegate at all. I tested the strongest case: a withdrawal whose proofs were made with the owner's own keys, signed by the permanent delegate. It fails with `OwnerMismatch`. Without the owner's secret key, the issuer couldn't have made those proofs in the first place.

### What the issuer still has

| Control | What it does to a hidden balance |
| --- | --- |
| Freeze authority | Works. A frozen account can't deposit, withdraw or send confidentially, so the funds can't go anywhere. They aren't recovered either: the treasury receives nothing |
| Permanent delegate | Nothing, until the owner withdraws to the public balance. From then on a seizure works as before |
| Auditor key | Decrypts the amount of every confidential transfer, and deposits and withdrawals are public anyway. The issuer knows how much is hidden and where it went, and still can't move it |
| Confidential transfer authority | Decides who gets in. An account it never approved can't deposit, so its balance stays public and seizable. There is no instruction to take an approval back |

On an ordinary mint, freezing and seizing stack: freeze to stop the funds moving, then seize them. On this mint the freeze still reaches everything, but a seizure only reaches what the user chose to leave public.

The order matters too. A frozen account can't be seized, because Token-2022 refuses any transfer out of a frozen account, including the permanent delegate's. The delegate needs the account thawed. Thawing an account with a hidden balance gives its owner a window to send that balance on to another approved account.

### What I would do as the issuer

1. Treat the confidential transfer approval as the real compliance gate. It is the last point where the issuer has full control, and it can't be undone. Approve an account only after sanctions screening, not just because it passed KYC.
2. When a sanction lands, freeze first. The freeze is the only control that reaches a hidden balance, and if the balance is still public it also blocks the deposit.
3. Seize a frozen account in one transaction: thaw, transfer to the treasury, freeze again. The owner never sees the account thawed.
4. Accept that a hidden balance belonging to a sanctioned user is frozen, not recovered. Getting it back needs the owner to withdraw, which means their cooperation or a court order. Until then the tokens stay in the supply.

If a regulator needs a guarantee that every balance can be seized, this mint can't give it while it also approves accounts for confidential transfers. The two requirements don't fit on one mint with these extensions. The manual approval policy is what lets the issuer choose, account by account, which requirement wins.

## The payment agent (extension)

[`payment-agent`](programs/payment-agent/src/lib.rs) is an Anchor program that sends tokens on a customer's behalf, the way a standing order or an automation would.

1. The customer calls `create_mandate`. It names an operator and one recipient account, and creates a mandate account at a program address derived from the customer's token account.
2. The customer approves the mandate as the delegate of their token account for some allowance. This is a plain Token-2022 `ApproveChecked` that the customer signs directly.
3. The operator calls `execute(amount)`. The program signs as the mandate and sends a `TransferCheckedWithFee` to the recipient. It reads the fee schedule from the mint with `StateWithExtensions` and takes the fee for the current epoch, the same way the client does in task 2.

The mandate limits the operator: nobody else can execute it, it can only pay the one recipient, and it can't go over the allowance. The customer can revoke the allowance at any time.

### CPI Guard

CPI Guard is a setting on a token account. With it on, Token-2022 refuses a transfer made by a program on the owner's behalf if the owner's own signature is the authority. That closes the usual way a malicious program drains an account: get the owner to sign one transaction, then move their tokens inside it.

A transfer signed by a delegate is still allowed, because the owner chose that delegate and that allowance up front. The tests show both sides:

- After the customer enables CPI Guard, the operator's `execute` works unmodified. It is the same instruction, built the same way, and the allowance keeps counting down.
- `transfer_as_owner` is a second instruction that passes the customer's own signature through the program. It works before CPI Guard is on and fails with `CpiGuardTransferBlocked` after.
- The customer can still raise the allowance with CPI Guard on, because they approve it directly and not through a program.

## Layout

```
token-22-ct/
├── Cargo.toml              workspace
├── Anchor.toml
├── rust-toolchain.toml     Rust 1.89.0
├── docs/tests.png          cargo test passing
├── programs/
│   └── payment-agent/      on-chain program for the extension
└── stablecoin/             client library: builds instructions, reads state
    ├── src/
    │   ├── lib.rs
    │   ├── mint.rs         tasks 1 and 5
    │   ├── transfer.rs     task 2
    │   ├── state.rs        task 3
    │   ├── kyc.rs          task 4
    │   └── confidential.rs task 6
    └── tests/
        ├── common/mod.rs   LiteSVM harness and issuer fixtures
        ├── harness.rs      checks the test validator itself
        ├── task1_mint.rs
        ├── task2_transfer_fee.rs
        ├── task3_state.rs
        ├── task4_kyc.rs
        ├── task5_confidential_mint.rs
        ├── task6_confidential_lifecycle.rs
        ├── finding_seizure_gap.rs
        ├── extension_payment_agent.rs
        └── fixtures/       Token-2022 and SPL Record program builds
```

Each task adds a module to `stablecoin/src` and a test file to `stablecoin/tests`.

## Running it

```bash
anchor build
```

```bash
cargo test
```

`anchor build` compiles the payment agent, which the extension tests load from `target/deploy`. Everything runs in LiteSVM, so there is no validator to start and nothing to deploy.

## Tests

91 tests across nine files in [`stablecoin/tests`](stablecoin/tests), plus the one Anchor generates for the program ID:

| File | Tests | What it covers |
| --- | --- | --- |
| `harness.rs` | 5 | The test validator has the programs the suite relies on |
| `task1_mint.rs` | 14 | Account length, instruction order, each extension's state, closing the mint |
| `task2_transfer_fee.rs` | 9 | The fee, its cap and rounding, fee changes across epochs, a stale fee |
| `task3_state.rs` | 8 | Both readers, and what a raw unpack gets wrong |
| `task4_kyc.rs` | 8 | Frozen until thawed, who can thaw, account thaw versus mint default |
| `task5_confidential_mint.rs` | 12 | The re-issued mint's extensions, manual approval, seizing a public balance |
| `task6_confidential_lifecycle.rs` | 16 | Every step of the confidential lifecycle and each gate on it |
| `finding_seizure_gap.rs` | 9 | The claims in the written finding |
| `extension_payment_agent.rs` | 10 | The mandate's limits and CPI Guard |

![cargo test passing](docs/tests.png)

## Versions

Confidential transfers only work when the client, the token program and the proof program agree on the proof format, so these are pinned as one set:

| Crate | Version | Why |
| --- | --- | --- |
| `litesvm` | 0.10.0 | Ships the ZK ElGamal proof program from Agave 3.1 and Token-2022 10.0.0 |
| `spl-token-2022-interface` | 2.1.0 | The interface Token-2022 10.0.0 was built against |
| `solana-zk-sdk` | 4.0.0 | The ZK SDK that proof program uses, so a proof made in a test verifies on chain |
| `spl-token-confidential-transfer-proof-generation` | 0.5.1 | Builds on `solana-zk-sdk` 4.0.0 |
| `spl-record` | 0.4.0 | Instructions for the record account that holds the range proof |
| `anchor-lang`, `anchor-spl` | 1.0.1 | The payment agent. Same version as my AMM, which resolves against the same Solana crates |
