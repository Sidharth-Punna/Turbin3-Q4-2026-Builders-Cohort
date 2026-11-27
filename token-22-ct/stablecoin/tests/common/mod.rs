//! LiteSVM harness shared by every integration test.
//!
//! Each file under `tests/` compiles this module on its own, so a helper
//! that one file doesn't call would otherwise warn as dead code.
#![allow(dead_code)]
// `send` returns LiteSVM's own result type, whose error carries the logs.
#![allow(clippy::result_large_err)]

use {
    litesvm::{types::TransactionResult, LiteSVM},
    solana_clock::Clock,
    solana_instruction::Instruction,
    solana_keypair::Keypair,
    solana_signer::Signer,
    solana_transaction::Transaction,
};

pub const LAMPORTS_PER_SOL: u64 = 1_000_000_000;

/// A fresh validator and a funded fee payer.
///
/// LiteSVM ships with Token-2022, the associated token account program and
/// the ZK ElGamal proof program already loaded.
pub fn setup() -> (LiteSVM, Keypair) {
    let mut svm = LiteSVM::new();
    let payer = funded_keypair(&mut svm);
    (svm, payer)
}

/// A new keypair holding 10 SOL.
pub fn funded_keypair(svm: &mut LiteSVM) -> Keypair {
    let keypair = Keypair::new();
    svm.airdrop(&keypair.pubkey(), 10 * LAMPORTS_PER_SOL)
        .expect("airdrop");
    keypair
}

/// Sends `instructions` as one transaction. `payer` pays the fee and signs.
/// `extra_signers` are the other required signers and must not repeat
/// `payer`.
pub fn send(
    svm: &mut LiteSVM,
    payer: &Keypair,
    extra_signers: &[&Keypair],
    instructions: &[Instruction],
) -> TransactionResult {
    let mut signers = vec![payer];
    signers.extend_from_slice(extra_signers);
    let transaction = Transaction::new_signed_with_payer(
        instructions,
        Some(&payer.pubkey()),
        &signers,
        svm.latest_blockhash(),
    );
    let result = svm.send_transaction(transaction);
    // A new blockhash lets a test send the same instructions twice.
    svm.expire_blockhash();
    result
}

/// Moves the clock to `epoch`. Token-2022 picks the transfer fee by epoch.
pub fn set_epoch(svm: &mut LiteSVM, epoch: u64) {
    let mut clock: Clock = svm.get_sysvar();
    clock.epoch = epoch;
    svm.set_sysvar(&clock);
}
