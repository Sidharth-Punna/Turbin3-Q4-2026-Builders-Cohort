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

pub fn collect_fees_ix(pool: &Pool, authority: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        amm_video::id(),
        &amm_video::instruction::CollectFees {}.data(),
        amm_video::accounts::CollectFees {
            authority: *authority,
            mint_x: pool.mint_x,
            mint_y: pool.mint_y,
            config: pool.config,
            treasury: pool.treasury,
            treasury_x: pool.treasury_x,
            treasury_y: pool.treasury_y,
            authority_x: ata(authority, &pool.mint_x),
            authority_y: ata(authority, &pool.mint_y),
            token_program: TOKEN_PROGRAM_ID,
            associated_token_program: ASSOCIATED_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        }
        .to_account_metas(None),
    )
}
