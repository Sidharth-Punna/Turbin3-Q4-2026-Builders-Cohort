# Program fixtures

Two on-chain programs the tests load into LiteSVM. Both are built from the crates as published on crates.io, with their default features.

| File | Built from | Why the tests need it |
| --- | --- | --- |
| `spl_token_2022.so` | `spl-token-2022` 10.0.0 | LiteSVM 0.10 ships this same version built without its `zk-ops` feature. In that build `Deposit`, `ApplyPendingBalance`, `Transfer` and `Withdraw` all return `InvalidInstructionData`. |
| `spl_record.so` | `spl-record` 0.4.0 | A confidential transfer stages its range proof in a record account. LiteSVM doesn't ship the Record program. |

`./build.sh` downloads both crates and rebuilds the binaries with `cargo build-sbf`. With Solana CLI 4.2.1 (cargo-build-sbf 4.1.0, platform-tools v1.54) it reproduces these files byte for byte:

```
24db677fc266984e65165d2a392b50a8b0328216bda6453211171b4401e22453  spl_token_2022.so
cbd4110e04458fe0d839dad93d0c5ceda65825e3394bd7f4395760aea719e6b4  spl_record.so
```
