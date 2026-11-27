# token-22-ct

A remittance stablecoin built from Token-2022 extensions, tested with LiteSVM.

Assignment: issue a stablecoin that charges a fee on every transfer, keeps new accounts frozen until KYC clears, carries its own metadata and can be closed. Then re-issue it with confidential transfers and a seizure authority, and work out where those two requirements collide.

## Status

Project setup only. No task is implemented yet.

- [ ] 1. Mint with TransferFeeConfig, MetadataPointer, DefaultAccountState (frozen) and MintCloseAuthority
- [ ] 2. Transfer with `transfer_checked_with_fee`, fee from `calculate_epoch_fee`
- [ ] 3. Read mint and account state through `StateWithExtensions`
- [ ] 4. Thaw one account after KYC
- [ ] 5. Re-issue the mint with PermanentDelegate and confidential transfers (manual approval)
- [ ] 6. Confidential lifecycle: configure, deposit, apply pending balance, transfer, withdraw
- [ ] Extension: on-chain program that transfers as a delegate, with CPI Guard on
- [ ] Written finding: a sanctioned user moves into the confidential balance before the permanent delegate acts

## Layout

```
token-22-ct/
├── Cargo.toml              workspace
├── rust-toolchain.toml     Rust 1.89.0
└── stablecoin/             client library: builds instructions, reads state
    ├── src/lib.rs
    └── tests/
        ├── common/mod.rs   LiteSVM harness shared by every test file
        └── harness.rs      checks the test validator itself
```

Each task adds a module to `stablecoin/src` and a test file to `stablecoin/tests`.

## Running it

```bash
cargo test
```

The tests run in LiteSVM, so there is no validator to start and nothing to deploy.

## Versions

Confidential transfers only work when the client, the token program and the proof program agree on the proof format, so these are pinned as one set:

| Crate | Version | Why |
| --- | --- | --- |
| `litesvm` | 0.10.0 | Ships the Token-2022 10.0.0 program and the ZK ElGamal proof program from Agave 3.1 |
| `spl-token-2022-interface` | 2.1.0 | The interface Token-2022 10.0.0 was built against |
| `solana-zk-sdk` | 4.0.0 | The ZK SDK that proof program uses, so a proof made in a test verifies on chain |
| `spl-token-confidential-transfer-proof-generation` | 0.5.1 | Builds on `solana-zk-sdk` 4.0.0 |
