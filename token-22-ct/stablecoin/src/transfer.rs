//! Transfers that state the fee they expect to pay.

use {
    crate::TOKEN_2022_PROGRAM_ID,
    solana_instruction::Instruction,
    solana_program_error::ProgramError,
    solana_pubkey::Pubkey,
    spl_token_2022_interface::{
        extension::{
            transfer_fee::{instruction::transfer_checked_with_fee, TransferFeeConfig},
            BaseStateWithExtensions, StateWithExtensions,
        },
        state::Mint,
    },
};

/// The fee Token-2022 will withhold from a transfer of `amount` during
/// `epoch`, worked out from the mint's own fee schedule.
///
/// A fee change only takes effect two epochs after it is set, so the mint
/// holds two fees at once. `calculate_epoch_fee` picks the one that applies.
pub fn expected_fee(mint_data: &[u8], epoch: u64, amount: u64) -> Result<u64, ProgramError> {
    let mint = StateWithExtensions::<Mint>::unpack(mint_data)?;
    mint.get_extension::<TransferFeeConfig>()?
        .calculate_epoch_fee(epoch, amount)
        .ok_or(ProgramError::ArithmeticOverflow)
}

/// A `TransferCheckedWithFee` of `amount` from `source` to `destination`.
///
/// `mint_data` is the mint account as it is on chain now and `current_epoch`
/// is the cluster's epoch. The fee is recomputed from them on every call. If
/// the fee on chain is different by the time the transfer lands, Token-2022
/// rejects it instead of charging the sender something they didn't agree to.
pub fn transfer_with_fee(
    mint_data: &[u8],
    current_epoch: u64,
    source: &Pubkey,
    mint: &Pubkey,
    destination: &Pubkey,
    authority: &Pubkey,
    amount: u64,
) -> Result<Instruction, ProgramError> {
    let decimals = StateWithExtensions::<Mint>::unpack(mint_data)?
        .base
        .decimals;
    let fee = expected_fee(mint_data, current_epoch, amount)?;
    transfer_checked_with_fee(
        &TOKEN_2022_PROGRAM_ID,
        source,
        mint,
        destination,
        authority,
        &[],
        amount,
        decimals,
        fee,
    )
}
