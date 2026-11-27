//! The stablecoin mint.

use {
    crate::TOKEN_2022_PROGRAM_ID,
    solana_instruction::Instruction,
    solana_program_error::ProgramError,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_system_interface::instruction::create_account,
    solana_zk_sdk::encryption::pod::elgamal::PodElGamalPubkey,
    spl_token_2022_interface::{
        extension::{
            confidential_transfer,
            confidential_transfer_fee::instruction::initialize_confidential_transfer_fee_config,
            default_account_state::instruction::initialize_default_account_state, metadata_pointer,
            transfer_fee::instruction::initialize_transfer_fee_config, ExtensionType, Length,
        },
        instruction::{
            initialize_mint2, initialize_mint_close_authority, initialize_permanent_delegate,
        },
        state::{AccountState, Mint},
    },
    spl_token_metadata_interface::state::TokenMetadata,
    spl_type_length_value::variable_len_pack::VariableLenPack,
    std::mem::size_of,
};

/// The fixed-size extensions on the mint, in the order they are initialized.
pub const MINT_EXTENSIONS: [ExtensionType; 4] = [
    ExtensionType::TransferFeeConfig,
    ExtensionType::MetadataPointer,
    ExtensionType::DefaultAccountState,
    ExtensionType::MintCloseAuthority,
];

/// The fixed-size extensions on the re-issued mint: the first mint's four,
/// then a seizure authority and confidential transfers.
///
/// Token-2022 refuses a mint that has both a transfer fee and confidential
/// transfers unless it also has `ConfidentialTransferFeeConfig`, which says
/// how the fee on a confidential transfer is encrypted.
pub const CONFIDENTIAL_MINT_EXTENSIONS: [ExtensionType; 7] = [
    ExtensionType::TransferFeeConfig,
    ExtensionType::MetadataPointer,
    ExtensionType::DefaultAccountState,
    ExtensionType::MintCloseAuthority,
    ExtensionType::PermanentDelegate,
    ExtensionType::ConfidentialTransferMint,
    ExtensionType::ConfidentialTransferFeeConfig,
];

/// Everything the issuer decides when the mint is created.
#[derive(Clone, Debug)]
pub struct MintConfig {
    pub decimals: u8,
    /// Mints new supply. Also signs the metadata write in [`create_mint`].
    pub mint_authority: Pubkey,
    /// Thaws an account once its owner has passed KYC.
    pub freeze_authority: Pubkey,
    /// Can change the transfer fee.
    pub transfer_fee_authority: Pubkey,
    /// Collects the fees withheld on transfers.
    pub withdraw_withheld_authority: Pubkey,
    pub transfer_fee_basis_points: u16,
    /// Cap on the fee of a single transfer, in base units.
    pub maximum_fee: u64,
    /// Can close the mint once the supply is zero.
    pub close_authority: Pubkey,
    /// Can update the metadata and move the metadata pointer.
    pub metadata_authority: Pubkey,
    pub name: String,
    pub symbol: String,
    pub uri: String,
}

/// What the re-issued mint adds to [`MintConfig`].
#[derive(Clone, Debug)]
pub struct ConfidentialMintConfig {
    pub mint: MintConfig,
    /// Can move or burn the public balance of any account. This is how the
    /// issuer seizes funds.
    pub permanent_delegate: Pubkey,
    /// Approves each account before it can use confidential transfers.
    pub confidential_transfer_authority: Pubkey,
    /// Whoever holds the matching secret key can decrypt the amount of every
    /// confidential transfer.
    pub auditor_elgamal_pubkey: PodElGamalPubkey,
    /// Fees withheld from confidential transfers are encrypted to this key.
    pub withdraw_withheld_authority_elgamal_pubkey: PodElGamalPubkey,
}

/// Length of the mint account with its fixed-size extensions.
pub fn mint_len() -> Result<usize, ProgramError> {
    ExtensionType::try_calculate_account_len::<Mint>(&MINT_EXTENSIONS)
}

/// Length of the re-issued mint account with its fixed-size extensions.
pub fn confidential_mint_len() -> Result<usize, ProgramError> {
    ExtensionType::try_calculate_account_len::<Mint>(&CONFIDENTIAL_MINT_EXTENSIONS)
}

/// Bytes the metadata entry adds to the mint: a type, a length and the value.
fn metadata_len(config: &MintConfig) -> Result<usize, ProgramError> {
    let metadata = TokenMetadata {
        name: config.name.clone(),
        symbol: config.symbol.clone(),
        uri: config.uri.clone(),
        ..Default::default()
    };
    Ok(size_of::<ExtensionType>() + size_of::<Length>() + metadata.get_packed_len()?)
}

/// Instructions that create the mint. They must run in one transaction signed
/// by `payer`, `mint` and `config.mint_authority`.
///
/// `InitializeMint2` rejects an account whose length doesn't match the
/// extensions already initialized on it, so all four extension inits come
/// first. The metadata is the opposite: it needs the mint authority's
/// signature, so it can only be written after.
pub fn create_mint(
    payer: &Pubkey,
    mint: &Pubkey,
    config: &MintConfig,
    rent: &Rent,
) -> Result<Vec<Instruction>, ProgramError> {
    build(payer, mint, config, mint_len()?, vec![], rent)
}

/// Instructions that create the re-issued mint: everything [`create_mint`]
/// sets up, plus a permanent delegate and confidential transfers that each
/// account needs the issuer's approval to use.
///
/// Confidential transfers can't be added to a mint that already exists, which
/// is why this is a new mint and not an upgrade of the first one. The signers
/// are the same as for [`create_mint`].
pub fn create_confidential_mint(
    payer: &Pubkey,
    mint: &Pubkey,
    config: &ConfidentialMintConfig,
    rent: &Rent,
) -> Result<Vec<Instruction>, ProgramError> {
    let token_program = &TOKEN_2022_PROGRAM_ID;
    let added_inits = vec![
        initialize_permanent_delegate(token_program, mint, &config.permanent_delegate)?,
        confidential_transfer::instruction::initialize_mint(
            token_program,
            mint,
            Some(config.confidential_transfer_authority),
            // Manual approval: a configured account stays unusable until the
            // authority approves it.
            false,
            Some(config.auditor_elgamal_pubkey),
        )?,
        initialize_confidential_transfer_fee_config(
            token_program,
            mint,
            Some(config.mint.transfer_fee_authority),
            &config.withdraw_withheld_authority_elgamal_pubkey,
        )?,
    ];
    build(
        payer,
        mint,
        &config.mint,
        confidential_mint_len()?,
        added_inits,
        rent,
    )
}

/// `added_inits` are the extension inits beyond the first mint's four, and
/// `space` is the account length for all of them together.
fn build(
    payer: &Pubkey,
    mint: &Pubkey,
    config: &MintConfig,
    space: usize,
    added_inits: Vec<Instruction>,
    rent: &Rent,
) -> Result<Vec<Instruction>, ProgramError> {
    let token_program = &TOKEN_2022_PROGRAM_ID;
    // Token-2022 grows the account when it writes the metadata but can't pay
    // for the extra rent, so the account is funded for its final length now.
    let lamports = rent.minimum_balance(space + metadata_len(config)?);

    let mut instructions = vec![
        create_account(payer, mint, lamports, space as u64, token_program),
        initialize_transfer_fee_config(
            token_program,
            mint,
            Some(&config.transfer_fee_authority),
            Some(&config.withdraw_withheld_authority),
            config.transfer_fee_basis_points,
            config.maximum_fee,
        )?,
        metadata_pointer::instruction::initialize(
            token_program,
            mint,
            Some(config.metadata_authority),
            Some(*mint),
        )?,
        initialize_default_account_state(token_program, mint, &AccountState::Frozen)?,
        initialize_mint_close_authority(token_program, mint, Some(&config.close_authority))?,
    ];
    instructions.extend(added_inits);
    instructions.push(initialize_mint2(
        token_program,
        mint,
        &config.mint_authority,
        Some(&config.freeze_authority),
        config.decimals,
    )?);
    instructions.push(spl_token_metadata_interface::instruction::initialize(
        token_program,
        mint,
        &config.metadata_authority,
        mint,
        &config.mint_authority,
        config.name.clone(),
        config.symbol.clone(),
        config.uri.clone(),
    ));
    Ok(instructions)
}
