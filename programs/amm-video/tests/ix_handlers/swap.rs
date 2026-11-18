use {
    super::{ata, Pool},
    anchor_lang::{
        solana_program::instruction::Instruction, system_program::ID as SYSTEM_PROGRAM_ID,
        InstructionData, ToAccountMetas,
    },
    anchor_spl::{
        associated_token::ID as ASSOCIATED_TOKEN_PROGRAM_ID, token::ID as TOKEN_PROGRAM_ID,
    },
    solana_pubkey::Pubkey,
};

/// Swap `amount_in` of X for Y when `is_x` is true, or of Y for X otherwise.
pub fn swap_ix(
    pool: &Pool,
    user: &Pubkey,
    is_x: bool,
    amount_in: u64,
    min_amount_out: u64,
) -> Instruction {
    Instruction::new_with_bytes(
        amm_video::id(),
        &amm_video::instruction::Swap {
            is_x,
            amount_in,
            min_amount_out,
        }
        .data(),
        amm_video::accounts::Swap {
            user: *user,
            mint_x: pool.mint_x,
            mint_y: pool.mint_y,
            config: pool.config,
            vault_x: pool.vault_x,
            vault_y: pool.vault_y,
            user_x: ata(user, &pool.mint_x),
            user_y: ata(user, &pool.mint_y),
            treasury: pool.treasury,
            treasury_x: pool.treasury_x,
            treasury_y: pool.treasury_y,
            token_program: TOKEN_PROGRAM_ID,
            associated_token_program: ASSOCIATED_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        }
        .to_account_metas(None),
    )
}
