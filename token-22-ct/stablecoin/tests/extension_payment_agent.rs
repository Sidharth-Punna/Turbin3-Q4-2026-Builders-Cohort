//! Extension: an on-chain program spends from a customer's account as the
//! delegate they approved, and keeps working once they turn CPI Guard on.
//!
//! Run `anchor build` first. The tests load the compiled program from
//! `target/deploy`.

mod common;

use {
    anchor_lang::{error::ErrorCode, InstructionData, ToAccountMetas},
    common::{token_error, Issuer, DECIMALS, FEE_BASIS_POINTS, MAXIMUM_FEE, TOKEN},
    litesvm::LiteSVM,
    payment_agent::MANDATE_SEED,
    solana_instruction::{error::InstructionError, Instruction},
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_signer::Signer,
    solana_transaction_error::TransactionError,
    spl_token_2022_interface::{
        error::TokenError,
        extension::{
            cpi_guard::instruction::enable_cpi_guard, transfer_fee::instruction::set_transfer_fee,
            ExtensionType,
        },
        instruction::{approve_checked, reallocate, revoke},
    },
    stablecoin::TOKEN_2022_PROGRAM_ID,
};

/// 0.5% of the 100 tokens the operator sends.
const FEE: u64 = TOKEN / 2;

/// Alice holds 1,000 tokens and has a mandate that lets the operator pay Bob
/// from her account. She has not approved any allowance yet.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    alice: Keypair,
    alice_account: Pubkey,
    bob_account: Pubkey,
    operator: Keypair,
    mandate: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    common::load_payment_agent(&mut svm);
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);
    let alice = common::funded_keypair(&mut svm);
    let alice_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &alice.pubkey());
    let bob_account = common::create_thawed_token_account(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &Keypair::new().pubkey(),
    );
    common::mint_tokens(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &alice_account,
        1_000 * TOKEN,
    );
    let operator = Keypair::new();
    let (mandate, _bump) = Pubkey::find_program_address(
        &[MANDATE_SEED, alice_account.as_ref()],
        &payment_agent::id(),
    );

    let create_mandate = Instruction {
        program_id: payment_agent::id(),
        accounts: payment_agent::accounts::CreateMandate {
            owner: alice.pubkey(),
            source: alice_account,
            destination: bob_account,
            mandate,
            system_program: anchor_lang::system_program::ID,
        }
        .to_account_metas(None),
        data: payment_agent::instruction::CreateMandate {
            operator: operator.pubkey(),
        }
        .data(),
    };
    common::send(&mut svm, &payer, &[&alice], &[create_mandate]).unwrap();

    World {
        svm,
        payer,
        issuer,
        mint,
        alice,
        alice_account,
        bob_account,
        operator,
        mandate,
    }
}

impl World {
    fn send(
        &mut self,
        signer: &Keypair,
        instructions: &[Instruction],
    ) -> Result<(), TransactionError> {
        common::send(&mut self.svm, &self.payer, &[signer], instructions)
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    /// Alice approves the mandate as her account's delegate for `amount`,
    /// directly with Token-2022.
    fn approve(&mut self, amount: u64) -> Result<(), TransactionError> {
        let approve = approve_checked(
            &TOKEN_2022_PROGRAM_ID,
            &self.alice_account,
            &self.mint,
            &self.mandate,
            &self.alice.pubkey(),
            &[],
            amount,
            DECIMALS,
        )
        .unwrap();
        let alice = self.alice.insecure_clone();
        self.send(&alice, &[approve])
    }

    /// The agent's `execute`, signed by `operator` and paying `destination`.
    fn execute_as(
        &mut self,
        operator: &Keypair,
        destination: &Pubkey,
        amount: u64,
    ) -> Result<(), TransactionError> {
        let execute = Instruction {
            program_id: payment_agent::id(),
            accounts: payment_agent::accounts::Execute {
                operator: operator.pubkey(),
                mandate: self.mandate,
                source: self.alice_account,
                mint: self.mint,
                destination: *destination,
                token_program: TOKEN_2022_PROGRAM_ID,
            }
            .to_account_metas(None),
            data: payment_agent::instruction::Execute { amount }.data(),
        };
        self.send(operator, &[execute])
    }

    /// The operator sends `amount` from Alice to Bob.
    fn execute(&mut self, amount: u64) -> Result<(), TransactionError> {
        let operator = self.operator.insecure_clone();
        let bob_account = self.bob_account;
        self.execute_as(&operator, &bob_account, amount)
    }

    /// Alice signs a transaction that has the program move her tokens with
    /// her own signature.
    fn transfer_as_owner(&mut self, amount: u64) -> Result<(), TransactionError> {
        let transfer = Instruction {
            program_id: payment_agent::id(),
            accounts: payment_agent::accounts::TransferAsOwner {
                owner: self.alice.pubkey(),
                source: self.alice_account,
                mint: self.mint,
                destination: self.bob_account,
                token_program: TOKEN_2022_PROGRAM_ID,
            }
            .to_account_metas(None),
            data: payment_agent::instruction::TransferAsOwner { amount }.data(),
        };
        let alice = self.alice.insecure_clone();
        self.send(&alice, &[transfer])
    }

    fn enable_cpi_guard(&mut self) {
        let instructions = [
            reallocate(
                &TOKEN_2022_PROGRAM_ID,
                &self.alice_account,
                &self.payer.pubkey(),
                &self.alice.pubkey(),
                &[],
                &[ExtensionType::CpiGuard],
            )
            .unwrap(),
            enable_cpi_guard(
                &TOKEN_2022_PROGRAM_ID,
                &self.alice_account,
                &self.alice.pubkey(),
                &[],
            )
            .unwrap(),
        ];
        let alice = self.alice.insecure_clone();
        self.send(&alice, &instructions).unwrap();
        assert!(common::token_account(&self.svm, &self.alice_account).cpi_guard_enabled);
    }

    fn bob_balance(&self) -> u64 {
        common::balance(&self.svm, &self.bob_account)
    }
}

fn anchor_error(code: ErrorCode) -> TransactionError {
    TransactionError::InstructionError(0, InstructionError::Custom(code as u32))
}

#[test]
fn operator_sends_within_the_allowance_without_the_customer_signing() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();

    world.execute(100 * TOKEN).unwrap();

    assert_eq!(world.bob_balance(), 100 * TOKEN - FEE);
    let alice_account = common::token_account(&world.svm, &world.alice_account);
    assert_eq!(alice_account.amount, 900 * TOKEN);
    assert_eq!(alice_account.delegate, Some(world.mandate));
    assert_eq!(alice_account.delegated_amount, 200 * TOKEN);
}

#[test]
fn a_mandate_moves_nothing_until_the_customer_approves_an_allowance() {
    let mut world = world();

    let error = world.execute(100 * TOKEN).unwrap_err();

    assert_eq!(error, token_error(TokenError::OwnerMismatch));
    assert_eq!(world.bob_balance(), 0);
}

#[test]
fn operator_cannot_send_more_than_the_allowance() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();

    let error = world.execute(301 * TOKEN).unwrap_err();

    assert_eq!(error, token_error(TokenError::InsufficientFunds));
    assert_eq!(world.bob_balance(), 0);
}

#[test]
fn nobody_but_the_operator_can_execute_the_mandate() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();
    let stranger = Keypair::new();
    let bob_account = world.bob_account;

    let error = world
        .execute_as(&stranger, &bob_account, 100 * TOKEN)
        .unwrap_err();

    assert_eq!(error, anchor_error(ErrorCode::ConstraintHasOne));
    assert_eq!(world.bob_balance(), 0);
}

#[test]
fn operator_cannot_pay_anyone_but_the_mandates_recipient() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();
    let operator = world.operator.insecure_clone();
    let operators_own_account = common::create_thawed_token_account(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &operator.pubkey(),
    );

    let error = world
        .execute_as(&operator, &operators_own_account, 100 * TOKEN)
        .unwrap_err();

    assert_eq!(error, anchor_error(ErrorCode::ConstraintHasOne));
    assert_eq!(common::balance(&world.svm, &operators_own_account), 0);
}

#[test]
fn customer_can_revoke_the_allowance() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();
    let alice = world.alice.insecure_clone();
    let revoke = revoke(
        &TOKEN_2022_PROGRAM_ID,
        &world.alice_account,
        &alice.pubkey(),
        &[],
    )
    .unwrap();

    world.send(&alice, &[revoke]).unwrap();

    let error = world.execute(100 * TOKEN).unwrap_err();
    assert_eq!(error, token_error(TokenError::OwnerMismatch));
}

#[test]
fn delegated_transfer_still_works_after_the_customer_enables_cpi_guard() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();
    world.execute(100 * TOKEN).unwrap();

    world.enable_cpi_guard();

    // The same instruction, built the same way, as before the guard.
    world.execute(100 * TOKEN).unwrap();
    assert_eq!(world.bob_balance(), 2 * (100 * TOKEN - FEE));
    assert_eq!(
        common::token_account(&world.svm, &world.alice_account).delegated_amount,
        100 * TOKEN
    );
}

#[test]
fn cpi_guard_stops_a_program_from_spending_with_the_customers_own_signature() {
    let mut world = world();

    // Without the guard, any program Alice signs for can move her tokens.
    world.transfer_as_owner(100 * TOKEN).unwrap();
    assert_eq!(world.bob_balance(), 100 * TOKEN - FEE);

    world.enable_cpi_guard();

    let error = world.transfer_as_owner(100 * TOKEN).unwrap_err();
    assert_eq!(error, token_error(TokenError::CpiGuardTransferBlocked));
    assert_eq!(world.bob_balance(), 100 * TOKEN - FEE);
}

#[test]
fn customer_can_still_raise_the_allowance_directly_with_cpi_guard_on() {
    let mut world = world();
    world.approve(100 * TOKEN).unwrap();
    world.enable_cpi_guard();

    world.approve(500 * TOKEN).unwrap();

    world.execute(400 * TOKEN).unwrap();
    assert_eq!(world.bob_balance(), 400 * TOKEN - 2 * TOKEN);
}

#[test]
fn agent_pays_the_fee_the_mint_charges_in_the_current_epoch() {
    let mut world = world();
    world.approve(300 * TOKEN).unwrap();
    let set_fee = set_transfer_fee(
        &TOKEN_2022_PROGRAM_ID,
        &world.mint,
        &world.issuer.transfer_fee_authority.pubkey(),
        &[],
        FEE_BASIS_POINTS * 2,
        MAXIMUM_FEE,
    )
    .unwrap();
    let fee_authority = world.issuer.transfer_fee_authority.insecure_clone();
    world.send(&fee_authority, &[set_fee]).unwrap();

    // The doubled fee is scheduled, not active yet.
    world.execute(100 * TOKEN).unwrap();
    assert_eq!(common::withheld_fee(&world.svm, &world.bob_account), FEE);

    let later = common::epoch(&world.svm) + 2;
    common::set_epoch(&mut world.svm, later);
    world.execute(100 * TOKEN).unwrap();
    assert_eq!(
        common::withheld_fee(&world.svm, &world.bob_account),
        FEE + 2 * FEE
    );
}
