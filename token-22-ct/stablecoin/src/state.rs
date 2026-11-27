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
    solana_zk_sdk::encryption::pod::elgamal::{PodElGamalCiphertext, PodElGamalPubkey},
    spl_token_2022_interface::{
        extension::{
            confidential_transfer::{ConfidentialTransferAccount, ConfidentialTransferMint},
            confidential_transfer_fee::{
                ConfidentialTransferFeeAmount, ConfidentialTransferFeeConfig,
            },
            cpi_guard::CpiGuard,
            default_account_state::DefaultAccountState,
            metadata_pointer::MetadataPointer,
            mint_close_authority::MintCloseAuthority,
            permanent_delegate::PermanentDelegate,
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
    /// The seizure authority. Only the re-issued mint has one.
    pub permanent_delegate: Option<Pubkey>,
    /// Only the re-issued mint has confidential transfers.
    pub confidential: Option<ConfidentialMintInfo>,
}

/// The confidential transfer settings of the re-issued mint.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfidentialMintInfo {
    /// Approves accounts for confidential transfers.
    pub authority: Option<Pubkey>,
    /// False under the manual policy: a configured account can't be used
    /// until the authority approves it.
    pub auto_approve_new_accounts: bool,
    pub auditor_elgamal_pubkey: Option<PodElGamalPubkey>,
    pub withdraw_withheld_authority_elgamal_pubkey: PodElGamalPubkey,
}

/// Reads the stablecoin mint from its account data.
///
/// Fails if the data isn't a mint or lacks one of the first mint's
/// extensions.
pub fn read_mint(data: &[u8]) -> Result<MintInfo, ProgramError> {
    let mint = StateWithExtensions::<Mint>::unpack(data)?;
    let extensions = mint.get_extension_types()?;
    let default_state = mint.get_extension::<DefaultAccountState>()?.state;

    let permanent_delegate = if extensions.contains(&ExtensionType::PermanentDelegate) {
        mint.get_extension::<PermanentDelegate>()?.delegate.into()
    } else {
        None
    };
    let confidential = if extensions.contains(&ExtensionType::ConfidentialTransferMint) {
        let settings = mint.get_extension::<ConfidentialTransferMint>()?;
        let fee = mint.get_extension::<ConfidentialTransferFeeConfig>()?;
        Some(ConfidentialMintInfo {
            authority: settings.authority.into(),
            auto_approve_new_accounts: settings.auto_approve_new_accounts.into(),
            auditor_elgamal_pubkey: settings.auditor_elgamal_pubkey.into(),
            withdraw_withheld_authority_elgamal_pubkey: fee
                .withdraw_withheld_authority_elgamal_pubkey,
        })
    } else {
        None
    };

    Ok(MintInfo {
        supply: mint.base.supply,
        decimals: mint.base.decimals,
        mint_authority: mint.base.mint_authority.into(),
        freeze_authority: mint.base.freeze_authority.into(),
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
        permanent_delegate,
        confidential,
        extensions,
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
    /// The encrypted balances. Present once the owner has configured the
    /// account for confidential transfers.
    pub confidential: Option<ConfidentialTransferAccount>,
    /// Fees withheld from confidential transfers into this account, encrypted
    /// to the issuer's key.
    pub confidential_withheld_fee: Option<PodElGamalCiphertext>,
    /// True if the owner has turned CPI Guard on.
    pub cpi_guard_enabled: bool,
}

/// Reads a token account of the stablecoin from its account data.
///
/// Fails if the data isn't a token account or has no `TransferFeeAmount`,
/// which every account of a fee-charging mint carries.
pub fn read_token_account(data: &[u8]) -> Result<TokenAccountInfo, ProgramError> {
    let account = StateWithExtensions::<Account>::unpack(data)?;
    let extensions = account.get_extension_types()?;

    let confidential = if extensions.contains(&ExtensionType::ConfidentialTransferAccount) {
        Some(*account.get_extension::<ConfidentialTransferAccount>()?)
    } else {
        None
    };
    let confidential_withheld_fee =
        if extensions.contains(&ExtensionType::ConfidentialTransferFeeAmount) {
            Some(
                account
                    .get_extension::<ConfidentialTransferFeeAmount>()?
                    .withheld_amount,
            )
        } else {
            None
        };

    let cpi_guard_enabled = extensions.contains(&ExtensionType::CpiGuard)
        && account.get_extension::<CpiGuard>()?.lock_cpi.into();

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
        extensions,
        confidential,
        confidential_withheld_fee,
        cpi_guard_enabled,
    })
}
