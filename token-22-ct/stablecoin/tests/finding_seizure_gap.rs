//! The written finding, as tests: what the issuer can and can't do once a
//! sanctioned customer has moved their balance into the confidential system.

mod common;

use {
    common::{token_error, Issuer, DECIMALS, TOKEN},
    litesvm::LiteSVM,
    solana_instruction::Instruction,
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_transaction_error::TransactionError,
    spl_token_2022_interface::{
        error::TokenError,
        instruction::{burn_checked, freeze_account},
        state::AccountState,
    },
    stablecoin::{
        confidential::{self, ConfidentialBalance, ConfidentialKeys, TransferProofAccounts},
        kyc::thaw_after_kyc,
        transfer::transfer_with_fee,
        TOKEN_2022_PROGRAM_ID,
    },
};

/// The re-issued mint, the issuer's treasury, and Mallory, who has passed
/// KYC, holds 1,000 public tokens and is about to be sanctioned.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    mallory: Keypair,
    mallory_account: Pubkey,
    treasury: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_confidential_mint(&mut svm, &payer, &issuer);
    let mallory = Keypair::new();
    let mallory_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &mallory.pubkey());
    let treasury = common::create_thawed_token_account(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &issuer.permanent_delegate.pubkey(),
    );
    common::mint_tokens(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &mallory_account,
        1_000 * TOKEN,
    );
    World {
        svm,
        payer,
        issuer,
        mint,
        mallory,
        mallory_account,
        treasury,
    }
}

/// Mallory has been approved for confidential transfers and has moved her
/// whole balance into the confidential system.
fn world_after_mallory_hides_her_balance() -> (World, ConfidentialKeys) {
    let mut world = world();
    let keys = common::configure_and_approve(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &world.mallory,
        &world.mallory_account,
    );
    world.deposit(1_000 * TOKEN).unwrap();
    let apply = confidential::apply_pending_balance(
        &world.data(&world.mallory_account),
        &world.mallory.pubkey(),
        &world.mallory_account,
        &keys,
    )
    .unwrap();
    let mallory = world.mallory.insecure_clone();
    world.send(&mallory, apply).unwrap();
    (world, keys)
}

impl World {
    fn data(&self, address: &Pubkey) -> Vec<u8> {
        self.svm.get_account(address).unwrap().data
    }

    fn send(&mut self, signer: &Keypair, instruction: Instruction) -> Result<(), TransactionError> {
        common::send(&mut self.svm, &self.payer, &[signer], &[instruction])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    fn send_all(
        &mut self,
        keyring: &[&Keypair],
        transactions: &[Vec<Instruction>],
    ) -> Result<(), TransactionError> {
        common::send_all(&mut self.svm, &self.payer, keyring, transactions)
            .map_err(|failure| failure.err)
    }

    /// Mallory deposits `amount` of her public balance.
    fn deposit(&mut self, amount: u64) -> Result<(), TransactionError> {
        let deposit = confidential::deposit(
            &self.data(&self.mint),
            &self.mallory.pubkey(),
            &self.mint,
            &self.mallory_account,
            amount,
        )
        .unwrap();
        let mallory = self.mallory.insecure_clone();
        self.send(&mallory, deposit)
    }

    /// The permanent delegate moves `amount` from Mallory to the treasury.
    fn seize(&mut self, amount: u64) -> Result<(), TransactionError> {
        let delegate = self.issuer.permanent_delegate.insecure_clone();
        let seize = transfer_with_fee(
            &self.data(&self.mint),
            common::epoch(&self.svm),
            &self.mallory_account,
            &self.mint,
            &self.treasury,
            &delegate.pubkey(),
            amount,
        )
        .unwrap();
        self.send(&delegate, seize)
    }

    /// A withdrawal of `amount` from Mallory's confidential balance, with
    /// proofs made from her keys and `authority` as the signer.
    fn withdraw_as(
        &mut self,
        authority: &Keypair,
        amount: u64,
        keys: &ConfidentialKeys,
    ) -> Result<(), TransactionError> {
        let range_context = Keypair::new();
        let transactions = confidential::withdraw(
            &self.data(&self.mint),
            &self.data(&self.mallory_account),
            &self.payer.pubkey(),
            &authority.pubkey(),
            &self.mint,
            &self.mallory_account,
            amount,
            keys,
            &range_context.pubkey(),
            &self.svm.get_sysvar::<Rent>(),
        )
        .unwrap();
        self.send_all(&[authority, &range_context], &transactions)
    }

    fn freeze_mallory(&mut self) {
        let freeze_authority = self.issuer.freeze_authority.insecure_clone();
        let freeze = freeze_account(
            &TOKEN_2022_PROGRAM_ID,
            &self.mallory_account,
            &self.mint,
            &freeze_authority.pubkey(),
            &[],
        )
        .unwrap();
        self.send(&freeze_authority, freeze).unwrap();
    }

    fn thaw_mallory(&mut self) {
        let freeze_authority = self.issuer.freeze_authority.insecure_clone();
        let thaw = thaw_after_kyc(
            &self.mint,
            &self.mallory_account,
            &freeze_authority.pubkey(),
        )
        .unwrap();
        self.send(&freeze_authority, thaw).unwrap();
    }

    fn hidden_balance(&self, keys: &ConfidentialKeys) -> ConfidentialBalance {
        common::confidential_balance(&self.svm, &self.mallory_account, keys)
    }
}

const ALL_HIDDEN: ConfidentialBalance = ConfidentialBalance {
    pending: 0,
    available: 1_000 * TOKEN,
};

#[test]
fn permanent_delegate_cannot_seize_a_balance_that_was_deposited() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();

    let error = world.seize(1_000 * TOKEN).unwrap_err();

    // The delegate's reach is the public balance, and that is now zero.
    assert_eq!(error, token_error(TokenError::InsufficientFunds));
    assert_eq!(common::balance(&world.svm, &world.mallory_account), 0);
    assert_eq!(common::balance(&world.svm, &world.treasury), 0);
    assert_eq!(world.hidden_balance(&keys), ALL_HIDDEN);
}

#[test]
fn permanent_delegate_cannot_burn_it_either() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();
    let delegate = world.issuer.permanent_delegate.insecure_clone();
    let burn = burn_checked(
        &TOKEN_2022_PROGRAM_ID,
        &world.mallory_account,
        &world.mint,
        &delegate.pubkey(),
        &[],
        1_000 * TOKEN,
        DECIMALS,
    )
    .unwrap();

    let error = world.send(&delegate, burn).unwrap_err();

    assert_eq!(error, token_error(TokenError::InsufficientFunds));
    assert_eq!(world.hidden_balance(&keys), ALL_HIDDEN);
}

#[test]
fn permanent_delegate_cannot_withdraw_it_even_with_proofs_from_the_owners_keys() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();
    let delegate = world.issuer.permanent_delegate.insecure_clone();

    // The proofs are valid: they are made from Mallory's own keys, which the
    // issuer would never have. The delegate still isn't an authority here.
    let error = world
        .withdraw_as(&delegate, 1_000 * TOKEN, &keys)
        .unwrap_err();

    assert_eq!(error, token_error(TokenError::OwnerMismatch));
    assert_eq!(world.hidden_balance(&keys), ALL_HIDDEN);
}

#[test]
fn freezing_the_account_stops_the_owner_from_withdrawing_the_balance() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();
    let mallory = world.mallory.insecure_clone();

    world.freeze_mallory();

    let error = world
        .withdraw_as(&mallory, 1_000 * TOKEN, &keys)
        .unwrap_err();
    assert_eq!(error, token_error(TokenError::AccountFrozen));
    // Frozen in place. The issuer hasn't recovered anything.
    assert_eq!(world.hidden_balance(&keys), ALL_HIDDEN);
    assert_eq!(common::balance(&world.svm, &world.treasury), 0);
}

#[test]
fn freezing_the_account_stops_the_owner_from_sending_the_balance_on() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();
    let accomplice = Keypair::new();
    let accomplice_account = common::create_thawed_token_account(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &accomplice.pubkey(),
    );
    common::configure_and_approve(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &accomplice,
        &accomplice_account,
    );
    let proof_keys: Vec<Keypair> = (0..6).map(|_| Keypair::new()).collect();
    let transactions = confidential::transfer(
        &world.data(&world.mint),
        &world.data(&world.mallory_account),
        &world.data(&accomplice_account),
        common::epoch(&world.svm),
        &world.payer.pubkey(),
        &world.mallory.pubkey(),
        &world.mint,
        &world.mallory_account,
        &accomplice_account,
        1_000 * TOKEN,
        &keys,
        &TransferProofAccounts {
            record: proof_keys[0].pubkey(),
            range: proof_keys[1].pubkey(),
            equality: proof_keys[2].pubkey(),
            ciphertext_validity: proof_keys[3].pubkey(),
            fee_sigma: proof_keys[4].pubkey(),
            fee_ciphertext_validity: proof_keys[5].pubkey(),
        },
        &world.svm.get_sysvar::<Rent>(),
    )
    .unwrap();

    world.freeze_mallory();

    let mallory = world.mallory.insecure_clone();
    let mut keyring: Vec<&Keypair> = proof_keys.iter().collect();
    keyring.push(&mallory);
    let error = world.send_all(&keyring, &transactions).unwrap_err();
    assert_eq!(error, token_error(TokenError::AccountFrozen));
    assert_eq!(world.hidden_balance(&keys), ALL_HIDDEN);
}

#[test]
fn the_balance_can_be_seized_again_only_after_the_owner_withdraws_it() {
    let (mut world, keys) = world_after_mallory_hides_her_balance();
    let mallory = world.mallory.insecure_clone();

    world.withdraw_as(&mallory, 1_000 * TOKEN, &keys).unwrap();
    world.seize(1_000 * TOKEN).unwrap();

    assert_eq!(common::balance(&world.svm, &world.mallory_account), 0);
    assert_eq!(
        common::balance(&world.svm, &world.treasury),
        1_000 * TOKEN - 5 * TOKEN
    );
}

#[test]
fn an_account_the_issuer_never_approved_cannot_hide_its_balance() {
    let mut world = world();
    let keys = ConfidentialKeys::derive(&world.mallory, &world.mallory_account).unwrap();
    let configure = confidential::configure_account(
        &world.payer.pubkey(),
        &world.mallory.pubkey(),
        &world.mint,
        &world.mallory_account,
        &keys,
    )
    .unwrap();
    common::send(&mut world.svm, &world.payer, &[&world.mallory], &configure).unwrap();

    let error = world.deposit(1_000 * TOKEN).unwrap_err();
    assert_eq!(
        error,
        token_error(TokenError::ConfidentialTransferAccountNotApproved)
    );

    world.seize(1_000 * TOKEN).unwrap();
    assert_eq!(common::balance(&world.svm, &world.mallory_account), 0);
}

#[test]
fn freezing_before_the_deposit_keeps_the_balance_public_and_seizable() {
    let mut world = world();
    common::configure_and_approve(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &world.mallory,
        &world.mallory_account,
    );

    world.freeze_mallory();

    let error = world.deposit(1_000 * TOKEN).unwrap_err();
    assert_eq!(error, token_error(TokenError::AccountFrozen));

    world.thaw_mallory();
    world.seize(1_000 * TOKEN).unwrap();
    assert_eq!(common::balance(&world.svm, &world.mallory_account), 0);
}

#[test]
fn thaw_seize_and_refreeze_in_one_transaction_leaves_the_owner_no_window() {
    let mut world = world();
    // Sanctioned while the balance is still public: freeze first.
    world.freeze_mallory();
    let freeze_authority = world.issuer.freeze_authority.insecure_clone();
    let delegate = world.issuer.permanent_delegate.insecure_clone();

    // A frozen account can't be seized, so the seizure sits between a thaw
    // and a freeze in the same transaction.
    let instructions = [
        thaw_after_kyc(
            &world.mint,
            &world.mallory_account,
            &freeze_authority.pubkey(),
        )
        .unwrap(),
        transfer_with_fee(
            &world.data(&world.mint),
            common::epoch(&world.svm),
            &world.mallory_account,
            &world.mint,
            &world.treasury,
            &delegate.pubkey(),
            1_000 * TOKEN,
        )
        .unwrap(),
        freeze_account(
            &TOKEN_2022_PROGRAM_ID,
            &world.mallory_account,
            &world.mint,
            &freeze_authority.pubkey(),
            &[],
        )
        .unwrap(),
    ];
    common::send(
        &mut world.svm,
        &world.payer,
        &[&freeze_authority, &delegate],
        &instructions,
    )
    .unwrap();

    let mallory_account = common::token_account(&world.svm, &world.mallory_account);
    assert_eq!(mallory_account.amount, 0);
    assert_eq!(mallory_account.state, AccountState::Frozen);
    assert_eq!(
        common::balance(&world.svm, &world.treasury),
        1_000 * TOKEN - 5 * TOKEN
    );
}
