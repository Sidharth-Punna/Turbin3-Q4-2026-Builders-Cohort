use {
    super::Pool,
    anchor_lang::{solana_program::instruction::Instruction, InstructionData, ToAccountMetas},
    solana_pubkey::Pubkey,
};

fn update_accounts(pool: &Pool, authority: &Pubkey) -> amm_video::accounts::Update {
    amm_video::accounts::Update {
        authority: *authority,
        config: pool.config,
    }
}

pub fn lock_ix(pool: &Pool, authority: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        amm_video::id(),
        &amm_video::instruction::Lock {}.data(),
        update_accounts(pool, authority).to_account_metas(None),
    )
}

pub fn unlock_ix(pool: &Pool, authority: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        amm_video::id(),
        &amm_video::instruction::Unlock {}.data(),
        update_accounts(pool, authority).to_account_metas(None),
    )
}
