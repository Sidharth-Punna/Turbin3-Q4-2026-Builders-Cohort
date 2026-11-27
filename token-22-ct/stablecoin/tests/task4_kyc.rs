//! Task 4: the freeze authority thaws one account after KYC, and nothing at
//! the mint level changes.

mod common;

use {
    common::{token_error, Issuer, TOKEN},
    litesvm::LiteSVM,
    solana_instruction::Instruction,
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_signer::Signer,
    solana_transaction_error::TransactionError,
    spl_token_2022_interface::{
        error::TokenError,
        extension::default_account_state::instruction::update_default_account_state,
        instruction::mint_to, state::AccountState,
    },
    stablecoin::{kyc::thaw_after_kyc, transfer::transfer_with_fee, TOKEN_2022_PROGRAM_ID},
};

/// A mint and a customer whose new account is still frozen.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    customer: Keypair,
    account: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);
    let customer = Keypair::new();
    let account = common::create_token_account(&mut svm, &payer, &mint, &customer.pubkey());
    World {
        svm,
        payer,
        issuer,
        mint,
        customer,
        account,
    }
}

impl World {
    fn send(&mut self, signer: &Keypair, instruction: Instruction) -> Result<(), TransactionError> {
        common::send(&mut self.svm, &self.payer, &[signer], &[instruction])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    /// The freeze authority thaws `account`.
    fn pass_kyc(&mut self, account: &Pubkey) {
        let thaw =
            thaw_after_kyc(&self.mint, account, &self.issuer.freeze_authority.pubkey()).unwrap();
        let freeze_authority = self.issuer.freeze_authority.insecure_clone();
        self.send(&freeze_authority, thaw).unwrap();
    }

    /// The mint authority mints 100 tokens to `account`.
    fn mint_100(&mut self, account: &Pubkey) -> Result<(), TransactionError> {
        let mint_to = mint_to(
            &TOKEN_2022_PROGRAM_ID,
            &self.mint,
            account,
            &self.issuer.mint_authority.pubkey(),
            &[],
            100 * TOKEN,
        )
        .unwrap();
        let mint_authority = self.issuer.mint_authority.insecure_clone();
        self.send(&mint_authority, mint_to)
    }

    fn state(&self, account: &Pubkey) -> AccountState {
        common::token_account(&self.svm, account).state
    }
}

#[test]
fn an_account_cannot_be_funded_before_kyc() {
    let mut world = world();
    let account = world.account;

    let error = world.mint_100(&account).unwrap_err();

    assert_eq!(error, token_error(TokenError::AccountFrozen));
}

#[test]
fn freeze_authority_thaws_the_account_after_kyc() {
    let mut world = world();
    let account = world.account;

    world.pass_kyc(&account);

    assert_eq!(world.state(&account), AccountState::Initialized);
    world.mint_100(&account).unwrap();
    assert_eq!(common::balance(&world.svm, &account), 100 * TOKEN);
}

#[test]
fn thawing_one_account_leaves_the_others_frozen() {
    let mut world = world();
    let account = world.account;
    let other = common::create_token_account(
        &mut world.svm,
        &world.payer,
        &world.mint,
        &Keypair::new().pubkey(),
    );

    world.pass_kyc(&account);

    assert_eq!(world.state(&other), AccountState::Frozen);
}

#[test]
fn thawing_an_account_leaves_the_mint_default_frozen() {
    let mut world = world();
    let account = world.account;

    world.pass_kyc(&account);

    assert_eq!(
        common::mint_info(&world.svm, &world.mint).default_account_state,
        AccountState::Frozen
    );
    let newcomer = common::create_token_account(
        &mut world.svm,
        &world.payer,
        &world.mint,
        &Keypair::new().pubkey(),
    );
    assert_eq!(world.state(&newcomer), AccountState::Frozen);
}

#[test]
fn the_customer_cannot_thaw_their_own_account() {
    let mut world = world();
    let thaw = thaw_after_kyc(&world.mint, &world.account, &world.customer.pubkey()).unwrap();
    let customer = world.customer.insecure_clone();

    let error = world.send(&customer, thaw).unwrap_err();

    assert_eq!(error, token_error(TokenError::OwnerMismatch));
    assert_eq!(world.state(&world.account), AccountState::Frozen);
}

#[test]
fn the_mint_authority_cannot_thaw_an_account() {
    let mut world = world();
    let thaw = thaw_after_kyc(
        &world.mint,
        &world.account,
        &world.issuer.mint_authority.pubkey(),
    )
    .unwrap();
    let mint_authority = world.issuer.mint_authority.insecure_clone();

    let error = world.send(&mint_authority, thaw).unwrap_err();

    assert_eq!(error, token_error(TokenError::OwnerMismatch));
    assert_eq!(world.state(&world.account), AccountState::Frozen);
}

#[test]
fn a_customer_cannot_pay_someone_who_has_not_passed_kyc() {
    let mut world = world();
    let account = world.account;
    world.pass_kyc(&account);
    world.mint_100(&account).unwrap();
    let stranger = common::create_token_account(
        &mut world.svm,
        &world.payer,
        &world.mint,
        &Keypair::new().pubkey(),
    );
    let transfer = transfer_with_fee(
        &world.svm.get_account(&world.mint).unwrap().data,
        common::epoch(&world.svm),
        &account,
        &world.mint,
        &stranger,
        &world.customer.pubkey(),
        10 * TOKEN,
    )
    .unwrap();
    let customer = world.customer.insecure_clone();

    let error = world.send(&customer, transfer).unwrap_err();

    assert_eq!(error, token_error(TokenError::AccountFrozen));
}

#[test]
fn changing_the_mint_default_does_not_thaw_existing_accounts() {
    let mut world = world();
    let open_the_default = update_default_account_state(
        &TOKEN_2022_PROGRAM_ID,
        &world.mint,
        &world.issuer.freeze_authority.pubkey(),
        &[],
        &AccountState::Initialized,
    )
    .unwrap();
    let freeze_authority = world.issuer.freeze_authority.insecure_clone();

    world.send(&freeze_authority, open_the_default).unwrap();

    // The account that already existed is still waiting for KYC.
    assert_eq!(world.state(&world.account), AccountState::Frozen);
    // Only accounts created from now on start usable.
    let newcomer = common::create_token_account(
        &mut world.svm,
        &world.payer,
        &world.mint,
        &Keypair::new().pubkey(),
    );
    assert_eq!(world.state(&newcomer), AccountState::Initialized);
}
