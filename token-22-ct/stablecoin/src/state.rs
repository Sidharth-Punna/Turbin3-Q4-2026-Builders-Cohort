//! Reads of mint and token account state.
//!
//! This is the only module that unpacks account data, and it only does so
//! through `StateWithExtensions`. A plain `Mint::unpack` or `Account::unpack`
//! rejects any account that carries extensions. Slicing off the base bytes to
//! get around that reads the account without its extensions and without
//! checking whether it is a mint or a token account.

use {
    solana_program_error::ProgramError,
    solana_pubkey::Pubkey,
    spl_token_2022_interface::{
        extension::{
            default_account_state::DefaultAccountState,
            metadata_pointer::MetadataPointer,
            mint_close_authority::MintCloseAuthority,
            transfer_fee::{TransferFeeAmount, TransferFeeConfig},
            BaseStateWithExtensions, ExtensionType, StateWithExtensions,
        },
        state::{Account, AccountState, Mint},
    },
    spl_token_metadata_interface::state::TokenMetadata,
};

/// The stablecoin mint and everything its extensions hold.
#[derive(Clone, Debug, PartialEq)]
pub struct MintInfo {
    pub supply: u64,
    pub decimals: u8,
    pub mint_authority: Option<Pubkey>,
    pub freeze_authority: Option<Pubkey>,
    /// Every extension on the mint, in the order it was initialized.
    pub extensions: Vec<ExtensionType>,
    pub transfer_fee: TransferFeeConfig,
    /// The account the metadata pointer names.
    pub metadata_address: Option<Pubkey>,
    pub metadata: TokenMetadata,
    /// The state every new token account starts in.
    pub default_account_state: AccountState,
    pub close_authority: Option<Pubkey>,
}

/// Reads the stablecoin mint from its account data.
///
/// Fails if the data isn't a mint or lacks one of the mint's extensions.
pub fn read_mint(data: &[u8]) -> Result<MintInfo, ProgramError> {
    let mint = StateWithExtensions::<Mint>::unpack(data)?;
    let default_state = mint.get_extension::<DefaultAccountState>()?.state;

    Ok(MintInfo {
        supply: mint.base.supply,
        decimals: mint.base.decimals,
        mint_authority: mint.base.mint_authority.into(),
        freeze_authority: mint.base.freeze_authority.into(),
        extensions: mint.get_extension_types()?,
        transfer_fee: *mint.get_extension::<TransferFeeConfig>()?,
        metadata_address: mint
            .get_extension::<MetadataPointer>()?
            .metadata_address
            .into(),
        metadata: mint.get_variable_len_extension::<TokenMetadata>()?,
        default_account_state: AccountState::try_from(default_state)
            .map_err(|_| ProgramError::InvalidAccountData)?,
        close_authority: mint
            .get_extension::<MintCloseAuthority>()?
            .close_authority
            .into(),
    })
}

/// A token account of the stablecoin.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenAccountInfo {
    pub mint: Pubkey,
    pub owner: Pubkey,
    /// Spendable balance in base units.
    pub amount: u64,
    pub state: AccountState,
    pub delegate: Option<Pubkey>,
    pub delegated_amount: u64,
    /// Transfer fees withheld on this account, waiting for the issuer.
    pub withheld_fee: u64,
    pub extensions: Vec<ExtensionType>,
}

/// Reads a token account of the stablecoin from its account data.
///
/// Fails if the data isn't a token account or has no `TransferFeeAmount`,
/// which every account of a fee-charging mint carries.
pub fn read_token_account(data: &[u8]) -> Result<TokenAccountInfo, ProgramError> {
    let account = StateWithExtensions::<Account>::unpack(data)?;

    Ok(TokenAccountInfo {
        mint: account.base.mint,
        owner: account.base.owner,
        amount: account.base.amount,
        state: account.base.state,
        delegate: account.base.delegate.into(),
        delegated_amount: account.base.delegated_amount,
        withheld_fee: account
            .get_extension::<TransferFeeAmount>()?
            .withheld_amount
            .into(),
        extensions: account.get_extension_types()?,
    })
}
