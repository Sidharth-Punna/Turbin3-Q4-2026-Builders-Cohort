//! The KYC gate.

use {
    crate::TOKEN_2022_PROGRAM_ID, solana_instruction::Instruction,
    solana_program_error::ProgramError, solana_pubkey::Pubkey,
    spl_token_2022_interface::instruction::thaw_account,
};

/// Thaws one customer's token account once they have passed KYC. Signed by
/// the mint's freeze authority.
///
/// It changes that one account and nothing on the mint. The mint's default
/// account state stays frozen, so the next new account still waits for its
/// own KYC.
pub fn thaw_after_kyc(
    mint: &Pubkey,
    token_account: &Pubkey,
    freeze_authority: &Pubkey,
) -> Result<Instruction, ProgramError> {
    thaw_account(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        mint,
        freeze_authority,
        &[],
    )
}
