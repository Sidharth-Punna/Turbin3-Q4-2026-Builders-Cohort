//! Task 2: transfers use `TransferCheckedWithFee`, with the fee taken from
//! the mint's schedule for the current epoch.

mod common;

use {
    common::{Issuer, FEE_BASIS_POINTS, MAXIMUM_FEE, TOKEN},
    litesvm::LiteSVM,
    solana_instruction::{error::InstructionError, Instruction},
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_signer::Signer,
    solana_transaction_error::TransactionError,
    spl_token_2022_interface::{
        error::TokenError,
        extension::transfer_fee::instruction::{set_transfer_fee, TransferFeeInstruction},
        instruction::TokenInstruction,
    },
    stablecoin::{
        transfer::{expected_fee, transfer_with_fee},
        TOKEN_2022_PROGRAM_ID,
    },
};

/// A mint and two customers who have passed KYC. Alice holds 10,000 tokens.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    alice: Keypair,
    alice_account: Pubkey,
    bob_account: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);
    let alice = Keypair::new();
    let bob = Keypair::new();
    let alice_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &alice.pubkey());
    let bob_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &bob.pubkey());
    common::mint_tokens(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &alice_account,
        10_000 * TOKEN,
    );
    World {
        svm,
        payer,
        issuer,
        mint,
        alice,
        alice_account,
        bob_account,
    }
}

impl World {
    fn mint_data(&self) -> Vec<u8> {
        self.svm.get_account(&self.mint).unwrap().data
    }

    /// Alice's transfer to Bob, built from the mint as it is on chain now.
    fn transfer(&self, amount: u64) -> Instruction {
        transfer_with_fee(
            &self.mint_data(),
            common::epoch(&self.svm),
            &self.alice_account,
            &self.mint,
            &self.bob_account,
            &self.alice.pubkey(),
            amount,
        )
        .unwrap()
    }

    fn send_as_alice(&mut self, instruction: Instruction) -> Result<(), TransactionError> {
        common::send(&mut self.svm, &self.payer, &[&self.alice], &[instruction])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }
}

fn token_error(error: TokenError) -> TransactionError {
    TransactionError::InstructionError(0, InstructionError::Custom(error as u32))
}

#[test]
fn builds_a_transfer_checked_with_fee_instruction() {
    let world = world();

    let instruction = world.transfer(100 * TOKEN);

    assert_eq!(instruction.program_id, TOKEN_2022_PROGRAM_ID);
    assert!(matches!(
        TokenInstruction::unpack(&instruction.data).unwrap(),
        TokenInstruction::TransferFeeExtension
    ));
    let TransferFeeInstruction::TransferCheckedWithFee { amount, fee, .. } =
        TransferFeeInstruction::unpack(&instruction.data[1..]).unwrap()
    else {
        panic!("not a TransferCheckedWithFee");
    };
    assert_eq!(amount, 100 * TOKEN);
    assert_eq!(fee, TOKEN / 2);
}

#[test]
fn fee_is_withheld_on_the_recipient_account() {
    let mut world = world();

    world.send_as_alice(world.transfer(100 * TOKEN)).unwrap();

    // 0.5% of 100 tokens.
    let fee = TOKEN / 2;
    assert_eq!(
        common::balance(&world.svm, &world.alice_account),
        9_900 * TOKEN
    );
    assert_eq!(
        common::balance(&world.svm, &world.bob_account),
        100 * TOKEN - fee
    );
    assert_eq!(common::withheld_fee(&world.svm, &world.bob_account), fee);
}

#[test]
fn fee_is_capped_at_the_maximum() {
    let mut world = world();
    // 0.5% of 5,000 tokens would be 25 tokens.
    let amount = 5_000 * TOKEN;

    let fee = expected_fee(&world.mint_data(), common::epoch(&world.svm), amount).unwrap();
    world.send_as_alice(world.transfer(amount)).unwrap();

    assert_eq!(fee, MAXIMUM_FEE);
    assert_eq!(
        common::withheld_fee(&world.svm, &world.bob_account),
        MAXIMUM_FEE
    );
    assert_eq!(
        common::balance(&world.svm, &world.bob_account),
        amount - MAXIMUM_FEE
    );
}

#[test]
fn fee_rounds_up_to_a_whole_base_unit() {
    let mut world = world();
    // 0.5% of 250 base units is 1.25.
    let amount = 250;

    let fee = expected_fee(&world.mint_data(), common::epoch(&world.svm), amount).unwrap();
    world.send_as_alice(world.transfer(amount)).unwrap();

    assert_eq!(fee, 2);
    assert_eq!(common::balance(&world.svm, &world.bob_account), 248);
    assert_eq!(common::withheld_fee(&world.svm, &world.bob_account), 2);
}

#[test]
fn a_fee_the_mint_does_not_charge_is_rejected() {
    let mut world = world();
    let mut instruction = world.transfer(100 * TOKEN);
    // The fee is the last eight bytes of the instruction data. Understate it.
    let fee_start = instruction.data.len() - 8;
    instruction.data[fee_start..].copy_from_slice(&1u64.to_le_bytes());

    let error = world.send_as_alice(instruction).unwrap_err();

    assert_eq!(error, token_error(TokenError::FeeMismatch));
    assert_eq!(common::balance(&world.svm, &world.bob_account), 0);
}

/// The issuer doubles the fee to 1%. Token-2022 schedules it two epochs out.
fn double_the_fee(world: &mut World) {
    let set_fee = set_transfer_fee(
        &TOKEN_2022_PROGRAM_ID,
        &world.mint,
        &world.issuer.transfer_fee_authority.pubkey(),
        &[],
        FEE_BASIS_POINTS * 2,
        MAXIMUM_FEE,
    )
    .unwrap();
    common::send(
        &mut world.svm,
        &world.payer,
        &[&world.issuer.transfer_fee_authority],
        &[set_fee],
    )
    .unwrap();
}

#[test]
fn a_new_fee_does_not_apply_before_its_epoch() {
    let mut world = world();
    double_the_fee(&mut world);
    let amount = 100 * TOKEN;
    let mint_data = world.mint_data();
    let epoch = common::epoch(&world.svm);

    assert_eq!(expected_fee(&mint_data, epoch, amount).unwrap(), TOKEN / 2);
    assert_eq!(
        expected_fee(&mint_data, epoch + 1, amount).unwrap(),
        TOKEN / 2
    );
    assert_eq!(expected_fee(&mint_data, epoch + 2, amount).unwrap(), TOKEN);

    world.send_as_alice(world.transfer(amount)).unwrap();
    assert_eq!(
        common::withheld_fee(&world.svm, &world.bob_account),
        TOKEN / 2
    );
}

#[test]
fn a_new_fee_applies_from_its_epoch() {
    let mut world = world();
    double_the_fee(&mut world);
    let later = common::epoch(&world.svm) + 2;
    common::set_epoch(&mut world.svm, later);

    world.send_as_alice(world.transfer(100 * TOKEN)).unwrap();

    assert_eq!(common::withheld_fee(&world.svm, &world.bob_account), TOKEN);
    assert_eq!(common::balance(&world.svm, &world.bob_account), 99 * TOKEN);
}

#[test]
fn a_fee_cached_before_the_change_is_rejected_once_it_applies() {
    let mut world = world();
    double_the_fee(&mut world);
    // Built now, so it carries today's 0.5%.
    let stale = world.transfer(100 * TOKEN);
    let later = common::epoch(&world.svm) + 2;
    common::set_epoch(&mut world.svm, later);

    let error = world.send_as_alice(stale).unwrap_err();

    assert_eq!(error, token_error(TokenError::FeeMismatch));
    assert_eq!(
        common::balance(&world.svm, &world.alice_account),
        10_000 * TOKEN
    );
}

#[test]
fn plain_transfer_is_rejected_by_a_fee_mint() {
    let mut world = world();
    #[allow(deprecated)]
    let plain = spl_token_2022_interface::instruction::transfer(
        &TOKEN_2022_PROGRAM_ID,
        &world.alice_account,
        &world.bob_account,
        &world.alice.pubkey(),
        &[],
        100 * TOKEN,
    )
    .unwrap();

    let error = world.send_as_alice(plain).unwrap_err();

    assert_eq!(error, token_error(TokenError::MintRequiredForTransfer));
}
