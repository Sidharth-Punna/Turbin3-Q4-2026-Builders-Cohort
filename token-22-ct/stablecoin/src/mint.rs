//! The stablecoin mint.

use {
    crate::TOKEN_2022_PROGRAM_ID,
    solana_instruction::Instruction,
    solana_program_error::ProgramError,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_system_interface::instruction::create_account,
    spl_token_2022_interface::{
        extension::{
            default_account_state::instruction::initialize_default_account_state, metadata_pointer,
            transfer_fee::instruction::initialize_transfer_fee_config, ExtensionType, Length,
        },
        instruction::{initialize_mint2, initialize_mint_close_authority},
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

/// Length of the mint account with its fixed-size extensions.
pub fn mint_len() -> Result<usize, ProgramError> {
    ExtensionType::try_calculate_account_len::<Mint>(&MINT_EXTENSIONS)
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
    let token_program = &TOKEN_2022_PROGRAM_ID;
    let space = mint_len()?;
    // Token-2022 grows the account when it writes the metadata but can't pay
    // for the extra rent, so the account is funded for its final length now.
    let lamports = rent.minimum_balance(space + metadata_len(config)?);

    Ok(vec![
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
        initialize_mint2(
            token_program,
            mint,
            &config.mint_authority,
            Some(&config.freeze_authority),
            config.decimals,
        )?,
        spl_token_metadata_interface::instruction::initialize(
            token_program,
            mint,
            &config.metadata_authority,
            mint,
            &config.mint_authority,
            config.name.clone(),
            config.symbol.clone(),
            config.uri.clone(),
        ),
    ])
}
