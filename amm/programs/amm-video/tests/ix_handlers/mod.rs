//! Instruction builders, one file per instruction.

pub mod collect_fees;
pub mod deposit;
pub mod initialize;
pub mod swap;
pub mod update;
pub mod withdraw;

pub use collect_fees::*;
pub use deposit::*;
pub use initialize::*;
pub use swap::*;
pub use update::*;
pub use withdraw::*;

use {
    amm_video::constants::{CONFIG_SEED, LP_SEED, TREASURY_SEED},
    anchor_spl::associated_token::get_associated_token_address,
    solana_pubkey::Pubkey,
};

/// Every address of one pool, derived the same way the program derives them.
pub struct Pool {
    pub seed: u64,
    pub mint_x: Pubkey,
    pub mint_y: Pubkey,
    pub config: Pubkey,
    pub mint_lp: Pubkey,
    pub vault_x: Pubkey,
    pub vault_y: Pubkey,
    pub treasury: Pubkey,
    pub treasury_x: Pubkey,
    pub treasury_y: Pubkey,
}

impl Pool {
    pub fn new(seed: u64, mint_x: Pubkey, mint_y: Pubkey) -> Self {
        let program_id = amm_video::id();
        let config =
            Pubkey::find_program_address(&[CONFIG_SEED, &seed.to_le_bytes()], &program_id).0;
        let mint_lp = Pubkey::find_program_address(&[LP_SEED, config.as_ref()], &program_id).0;
        let treasury =
            Pubkey::find_program_address(&[TREASURY_SEED, config.as_ref()], &program_id).0;

        Self {
            seed,
            mint_x,
            mint_y,
            config,
            mint_lp,
            vault_x: ata(&config, &mint_x),
            vault_y: ata(&config, &mint_y),
            treasury,
            treasury_x: ata(&treasury, &mint_x),
            treasury_y: ata(&treasury, &mint_y),
        }
    }
}

/// Associated token account of `owner` for `mint`.
pub fn ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    get_associated_token_address(owner, mint)
}
