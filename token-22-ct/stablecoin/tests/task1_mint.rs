//! Task 1: a mint with TransferFeeConfig, MetadataPointer, DefaultAccountState
//! and MintCloseAuthority, plus its own metadata.

mod common;

use {
    common::{Issuer, DECIMALS, FEE_BASIS_POINTS, MAXIMUM_FEE, NAME, SYMBOL, URI},
    solana_instruction::{error::InstructionError, Instruction},
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_system_interface::instruction::SystemInstruction,
    solana_transaction_error::TransactionError,
    spl_associated_token_account_interface::{
        address::get_associated_token_address_with_program_id,
        instruction::create_associated_token_account,
    },
    spl_token_2022_interface::{
        extension::{
            default_account_state::DefaultAccountState, metadata_pointer::MetadataPointer,
            mint_close_authority::MintCloseAuthority, transfer_fee::TransferFeeConfig,
            BaseStateWithExtensions, ExtensionType, StateWithExtensions,
        },
        instruction::{close_account, TokenInstruction},
        state::{Account, AccountState, Mint},
    },
    spl_token_metadata_interface::{instruction::TokenMetadataInstruction, state::TokenMetadata},
    stablecoin::{mint::create_mint, TOKEN_2022_PROGRAM_ID},
};

/// The instructions `create_mint` returns for a new mint address.
fn mint_instructions(payer: &Keypair, issuer: &Issuer, rent: &Rent) -> (Keypair, Vec<Instruction>) {
    let mint = Keypair::new();
    let instructions =
        create_mint(&payer.pubkey(), &mint.pubkey(), &issuer.mint_config(), rent).unwrap();
    (mint, instructions)
}

/// Names a Token-2022 instruction the way the program itself decodes it.
fn kind(instruction: &Instruction) -> &'static str {
    assert_eq!(instruction.program_id, TOKEN_2022_PROGRAM_ID);
    match TokenInstruction::unpack(&instruction.data) {
        Ok(TokenInstruction::TransferFeeExtension) => "TransferFeeExtension",
        Ok(TokenInstruction::MetadataPointerExtension) => "MetadataPointerExtension",
        Ok(TokenInstruction::DefaultAccountStateExtension) => "DefaultAccountStateExtension",
        Ok(TokenInstruction::InitializeMintCloseAuthority { .. }) => "InitializeMintCloseAuthority",
        Ok(TokenInstruction::InitializeMint2 { .. }) => "InitializeMint2",
        Ok(_) => "another token instruction",
        Err(_) => match TokenMetadataInstruction::unpack(&instruction.data) {
            Ok(TokenMetadataInstruction::Initialize(_)) => "TokenMetadata Initialize",
            _ => "unknown",
        },
    }
}

#[test]
fn account_is_allocated_with_the_length_from_try_calculate_account_len() {
    let (svm, payer) = common::setup();
    let (_mint, instructions) =
        mint_instructions(&payer, &Issuer::generate(), &svm.get_sysvar::<Rent>());

    let SystemInstruction::CreateAccount { space, owner, .. } =
        bincode::deserialize(&instructions[0].data).unwrap()
    else {
        panic!("the first instruction is not CreateAccount");
    };

    let expected = ExtensionType::try_calculate_account_len::<Mint>(&[
        ExtensionType::TransferFeeConfig,
        ExtensionType::MetadataPointer,
        ExtensionType::DefaultAccountState,
        ExtensionType::MintCloseAuthority,
    ])
    .unwrap();
    assert_eq!(space as usize, expected);
    assert_eq!(owner, TOKEN_2022_PROGRAM_ID);
}

#[test]
fn every_extension_init_comes_before_initialize_mint() {
    let (svm, payer) = common::setup();
    let (_mint, instructions) =
        mint_instructions(&payer, &Issuer::generate(), &svm.get_sysvar::<Rent>());

    let order: Vec<_> = instructions[1..].iter().map(kind).collect();

    assert_eq!(
        order,
        [
            "TransferFeeExtension",
            "MetadataPointerExtension",
            "DefaultAccountStateExtension",
            "InitializeMintCloseAuthority",
            "InitializeMint2",
            "TokenMetadata Initialize",
        ]
    );
}

#[test]
fn initialize_mint_before_the_extension_inits_is_rejected() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let (mint, mut instructions) = mint_instructions(&payer, &issuer, &svm.get_sysvar::<Rent>());
    let initialize_mint = instructions.remove(5);
    instructions.insert(1, initialize_mint);

    let failure = common::send(
        &mut svm,
        &payer,
        &[&mint, &issuer.mint_authority],
        &instructions,
    )
    .unwrap_err();

    assert_eq!(
        failure.err,
        TransactionError::InstructionError(1, InstructionError::InvalidAccountData)
    );
}

#[test]
fn mint_holds_the_four_extensions_and_its_metadata() {
    let (mut svm, payer) = common::setup();
    let mint = common::create_mint(&mut svm, &payer, &Issuer::generate());

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();

    assert_eq!(
        state.get_extension_types().unwrap(),
        [
            ExtensionType::TransferFeeConfig,
            ExtensionType::MetadataPointer,
            ExtensionType::DefaultAccountState,
            ExtensionType::MintCloseAuthority,
            ExtensionType::TokenMetadata,
        ]
    );
}

#[test]
fn mint_is_funded_for_exactly_its_final_length() {
    let (mut svm, payer) = common::setup();
    let mint = common::create_mint(&mut svm, &payer, &Issuer::generate());

    let account = svm.get_account(&mint).unwrap();

    assert!(account.data.len() > stablecoin::mint::mint_len().unwrap());
    assert_eq!(
        account.lamports,
        svm.minimum_balance_for_rent_exemption(account.data.len())
    );
}

#[test]
fn base_mint_records_the_decimals_and_authorities() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();

    assert_eq!(state.base.decimals, DECIMALS);
    assert_eq!(state.base.supply, 0);
    assert_eq!(
        Option::from(state.base.mint_authority),
        Some(issuer.mint_authority.pubkey())
    );
    assert_eq!(
        Option::from(state.base.freeze_authority),
        Some(issuer.freeze_authority.pubkey())
    );
}

#[test]
fn transfer_fee_config_holds_the_fee_and_its_authorities() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();
    let config = state.get_extension::<TransferFeeConfig>().unwrap();

    for fee in [config.older_transfer_fee, config.newer_transfer_fee] {
        assert_eq!(u16::from(fee.transfer_fee_basis_points), FEE_BASIS_POINTS);
        assert_eq!(u64::from(fee.maximum_fee), MAXIMUM_FEE);
    }
    assert_eq!(
        Option::<Pubkey>::from(config.transfer_fee_config_authority),
        Some(issuer.transfer_fee_authority.pubkey())
    );
    assert_eq!(
        Option::<Pubkey>::from(config.withdraw_withheld_authority),
        Some(issuer.withdraw_withheld_authority.pubkey())
    );
    assert_eq!(u64::from(config.withheld_amount), 0);
}

#[test]
fn metadata_pointer_points_at_the_mint_itself() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();
    let pointer = state.get_extension::<MetadataPointer>().unwrap();

    assert_eq!(Option::<Pubkey>::from(pointer.metadata_address), Some(mint));
    assert_eq!(
        Option::<Pubkey>::from(pointer.authority),
        Some(issuer.metadata_authority.pubkey())
    );
}

#[test]
fn metadata_is_stored_on_the_mint() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();
    let metadata = state.get_variable_len_extension::<TokenMetadata>().unwrap();

    assert_eq!(metadata.mint, mint);
    assert_eq!(metadata.name, NAME);
    assert_eq!(metadata.symbol, SYMBOL);
    assert_eq!(metadata.uri, URI);
    assert_eq!(
        Option::<Pubkey>::from(metadata.update_authority),
        Some(issuer.metadata_authority.pubkey())
    );
}

#[test]
fn default_account_state_is_frozen() {
    let (mut svm, payer) = common::setup();
    let mint = common::create_mint(&mut svm, &payer, &Issuer::generate());

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();
    let default_state = state.get_extension::<DefaultAccountState>().unwrap();

    assert_eq!(default_state.state, AccountState::Frozen as u8);
}

#[test]
fn new_token_account_starts_frozen() {
    let (mut svm, payer) = common::setup();
    let mint = common::create_mint(&mut svm, &payer, &Issuer::generate());
    let user = Keypair::new().pubkey();

    let create =
        create_associated_token_account(&payer.pubkey(), &user, &mint, &TOKEN_2022_PROGRAM_ID);
    common::send(&mut svm, &payer, &[], &[create]).unwrap();

    let address =
        get_associated_token_address_with_program_id(&user, &mint, &TOKEN_2022_PROGRAM_ID);
    let account = svm.get_account(&address).unwrap();
    let state = StateWithExtensions::<Account>::unpack(&account.data).unwrap();
    assert_eq!(state.base.state, AccountState::Frozen);
}

#[test]
fn close_authority_is_recorded_on_the_mint() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let account = svm.get_account(&mint).unwrap();
    let state = StateWithExtensions::<Mint>::unpack(&account.data).unwrap();
    let extension = state.get_extension::<MintCloseAuthority>().unwrap();

    assert_eq!(
        Option::<Pubkey>::from(extension.close_authority),
        Some(issuer.close_authority.pubkey())
    );
}

#[test]
fn close_authority_closes_the_mint_and_recovers_its_rent() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);
    let rent = svm.get_account(&mint).unwrap().lamports;
    let destination = Keypair::new().pubkey();

    let close = close_account(
        &TOKEN_2022_PROGRAM_ID,
        &mint,
        &destination,
        &issuer.close_authority.pubkey(),
        &[],
    )
    .unwrap();
    common::send(&mut svm, &payer, &[&issuer.close_authority], &[close]).unwrap();

    assert_eq!(svm.get_balance(&mint).unwrap_or(0), 0);
    assert_eq!(svm.get_balance(&destination), Some(rent));
}

#[test]
fn mint_authority_cannot_close_the_mint() {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);

    let close = close_account(
        &TOKEN_2022_PROGRAM_ID,
        &mint,
        &payer.pubkey(),
        &issuer.mint_authority.pubkey(),
        &[],
    )
    .unwrap();
    common::send(&mut svm, &payer, &[&issuer.mint_authority], &[close]).unwrap_err();

    assert!(svm
        .get_account(&mint)
        .is_some_and(|account| account.lamports > 0));
}
