//! Task 5: the mint is re-issued with a permanent delegate and confidential
//! transfers that each account needs the issuer's approval to use.

mod common;

use {
    common::{token_error, Issuer, TOKEN},
    litesvm::LiteSVM,
    solana_instruction::Instruction,
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_system_interface::instruction::SystemInstruction,
    solana_transaction_error::TransactionError,
    spl_token_2022_interface::{
        error::TokenError,
        extension::{confidential_transfer, ExtensionType},
        instruction::{burn_checked, freeze_account},
        state::{AccountState, Mint},
    },
    stablecoin::{
        kyc::thaw_after_kyc,
        mint::{create_confidential_mint, MINT_EXTENSIONS},
        transfer::transfer_with_fee,
        TOKEN_2022_PROGRAM_ID,
    },
};

/// The re-issued mint, a customer holding 1,000 tokens and the issuer's
/// treasury account.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    customer_account: Pubkey,
    treasury: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_confidential_mint(&mut svm, &payer, &issuer);
    let customer_account = common::create_thawed_token_account(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &Keypair::new().pubkey(),
    );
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
        &customer_account,
        1_000 * TOKEN,
    );
    World {
        svm,
        payer,
        issuer,
        mint,
        customer_account,
        treasury,
    }
}

impl World {
    fn send(&mut self, signer: &Keypair, instruction: Instruction) -> Result<(), TransactionError> {
        common::send(&mut self.svm, &self.payer, &[signer], &[instruction])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    /// A transfer of the customer's tokens to the treasury, signed by
    /// `authority` and not by the customer.
    fn take(&self, authority: &Pubkey, amount: u64) -> Instruction {
        transfer_with_fee(
            &self.svm.get_account(&self.mint).unwrap().data,
            common::epoch(&self.svm),
            &self.customer_account,
            &self.mint,
            &self.treasury,
            authority,
            amount,
        )
        .unwrap()
    }
}

#[test]
fn confidential_transfers_cannot_be_added_to_the_first_mint() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let first_mint = common::create_mint(&mut svm, &payer, &issuer);
    let add_confidential_transfers = confidential_transfer::instruction::initialize_mint(
        &TOKEN_2022_PROGRAM_ID,
        &first_mint,
        Some(issuer.confidential_transfer_authority.pubkey()),
        false,
        None,
    )
    .unwrap();

    let failure = common::send(&mut svm, &payer, &[], &[add_confidential_transfers]).unwrap_err();

    assert_eq!(failure.err, token_error(TokenError::AlreadyInUse));
    let info = common::mint_info(&svm, &first_mint);
    assert_eq!(info.confidential, None);
    assert_eq!(info.permanent_delegate, None);
}

#[test]
fn account_is_allocated_with_the_length_from_try_calculate_account_len() {
    let (svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let instructions = create_confidential_mint(
        &payer.pubkey(),
        &Keypair::new().pubkey(),
        &issuer.confidential_mint_config(),
        &svm.get_sysvar::<Rent>(),
    )
    .unwrap();

    let SystemInstruction::CreateAccount { space, .. } =
        bincode::deserialize(&instructions[0].data).unwrap()
    else {
        panic!("the first instruction is not CreateAccount");
    };

    let expected = ExtensionType::try_calculate_account_len::<Mint>(&[
        ExtensionType::TransferFeeConfig,
        ExtensionType::MetadataPointer,
        ExtensionType::DefaultAccountState,
        ExtensionType::MintCloseAuthority,
        ExtensionType::PermanentDelegate,
        ExtensionType::ConfidentialTransferMint,
        ExtensionType::ConfidentialTransferFeeConfig,
    ])
    .unwrap();
    assert_eq!(space as usize, expected);
}

#[test]
fn every_extension_init_comes_before_initialize_mint() {
    let (svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let instructions = create_confidential_mint(
        &payer.pubkey(),
        &Keypair::new().pubkey(),
        &issuer.confidential_mint_config(),
        &svm.get_sysvar::<Rent>(),
    )
    .unwrap();

    let order: Vec<_> = instructions[1..].iter().map(common::kind).collect();

    assert_eq!(
        order,
        [
            "TransferFeeExtension",
            "MetadataPointerExtension",
            "DefaultAccountStateExtension",
            "InitializeMintCloseAuthority",
            "InitializePermanentDelegate",
            "ConfidentialTransferExtension",
            "ConfidentialTransferFeeExtension",
            "InitializeMint2",
            "TokenMetadata Initialize",
        ]
    );
}

#[test]
fn reissued_mint_carries_the_first_mints_extensions_and_adds_three() {
    let world = world();

    let extensions = common::mint_info(&world.svm, &world.mint).extensions;

    assert_eq!(extensions[..4], MINT_EXTENSIONS);
    assert_eq!(
        extensions[4..],
        [
            ExtensionType::PermanentDelegate,
            ExtensionType::ConfidentialTransferMint,
            ExtensionType::ConfidentialTransferFeeConfig,
            ExtensionType::TokenMetadata,
        ]
    );
}

#[test]
fn reissued_mint_keeps_the_first_mints_settings() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let first_mint = common::create_mint(&mut svm, &payer, &issuer);
    let reissued_mint = common::create_confidential_mint(&mut svm, &payer, &issuer);

    let first = common::mint_info(&svm, &first_mint);
    let reissued = common::mint_info(&svm, &reissued_mint);

    assert_eq!(reissued.decimals, first.decimals);
    assert_eq!(reissued.mint_authority, first.mint_authority);
    assert_eq!(reissued.freeze_authority, first.freeze_authority);
    assert_eq!(reissued.transfer_fee, first.transfer_fee);
    assert_eq!(reissued.default_account_state, AccountState::Frozen);
    assert_eq!(reissued.close_authority, first.close_authority);
    assert_eq!(reissued.metadata_address, Some(reissued_mint));
    assert_eq!(reissued.metadata.name, first.metadata.name);
    assert_eq!(reissued.metadata.symbol, first.metadata.symbol);
    assert_eq!(reissued.metadata.uri, first.metadata.uri);
}

#[test]
fn permanent_delegate_is_recorded_on_the_mint() {
    let world = world();

    let info = common::mint_info(&world.svm, &world.mint);

    assert_eq!(
        info.permanent_delegate,
        Some(world.issuer.permanent_delegate.pubkey())
    );
}

#[test]
fn confidential_accounts_wait_for_the_issuers_approval() {
    let world = world();

    let confidential = common::mint_info(&world.svm, &world.mint)
        .confidential
        .unwrap();

    assert!(!confidential.auto_approve_new_accounts);
    assert_eq!(
        confidential.authority,
        Some(world.issuer.confidential_transfer_authority.pubkey())
    );
}

#[test]
fn auditor_and_fee_keys_are_recorded_on_the_mint() {
    let world = world();

    let confidential = common::mint_info(&world.svm, &world.mint)
        .confidential
        .unwrap();

    assert_eq!(
        confidential.auditor_elgamal_pubkey,
        Some((*world.issuer.auditor.pubkey()).into())
    );
    assert_eq!(
        confidential.withdraw_withheld_authority_elgamal_pubkey,
        (*world.issuer.withheld_fee_decryptor.pubkey()).into()
    );
}

#[test]
fn permanent_delegate_seizes_a_public_balance_without_the_owner() {
    let mut world = world();
    let delegate = world.issuer.permanent_delegate.insecure_clone();

    let seize = world.take(&delegate.pubkey(), 1_000 * TOKEN);
    world.send(&delegate, seize).unwrap();

    assert_eq!(common::balance(&world.svm, &world.customer_account), 0);
    // A seizure is a transfer like any other, so it pays the transfer fee.
    let fee = 5 * TOKEN;
    assert_eq!(
        common::balance(&world.svm, &world.treasury),
        1_000 * TOKEN - fee
    );
    assert_eq!(common::withheld_fee(&world.svm, &world.treasury), fee);
}

#[test]
fn permanent_delegate_can_burn_a_balance_instead() {
    let mut world = world();
    let delegate = world.issuer.permanent_delegate.insecure_clone();
    let burn = burn_checked(
        &TOKEN_2022_PROGRAM_ID,
        &world.customer_account,
        &world.mint,
        &delegate.pubkey(),
        &[],
        1_000 * TOKEN,
        common::DECIMALS,
    )
    .unwrap();

    world.send(&delegate, burn).unwrap();

    assert_eq!(common::balance(&world.svm, &world.customer_account), 0);
    assert_eq!(common::mint_info(&world.svm, &world.mint).supply, 0);
}

#[test]
fn nobody_else_can_take_a_customers_tokens() {
    let mut world = world();
    let mint_authority = world.issuer.mint_authority.insecure_clone();

    let take = world.take(&mint_authority.pubkey(), 1_000 * TOKEN);
    let error = world.send(&mint_authority, take).unwrap_err();

    assert_eq!(error, token_error(TokenError::OwnerMismatch));
    assert_eq!(
        common::balance(&world.svm, &world.customer_account),
        1_000 * TOKEN
    );
}

#[test]
fn a_frozen_account_has_to_be_thawed_before_it_can_be_seized() {
    let mut world = world();
    let delegate = world.issuer.permanent_delegate.insecure_clone();
    let freeze_authority = world.issuer.freeze_authority.insecure_clone();
    let freeze = freeze_account(
        &TOKEN_2022_PROGRAM_ID,
        &world.customer_account,
        &world.mint,
        &freeze_authority.pubkey(),
        &[],
    )
    .unwrap();
    world.send(&freeze_authority, freeze).unwrap();

    let seize = world.take(&delegate.pubkey(), 1_000 * TOKEN);
    let error = world.send(&delegate, seize.clone()).unwrap_err();
    assert_eq!(error, token_error(TokenError::AccountFrozen));

    let thaw = thaw_after_kyc(
        &world.mint,
        &world.customer_account,
        &freeze_authority.pubkey(),
    )
    .unwrap();
    world.send(&freeze_authority, thaw).unwrap();
    world.send(&delegate, seize).unwrap();
    assert_eq!(common::balance(&world.svm, &world.customer_account), 0);
}
