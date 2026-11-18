use anchor_lang::prelude::*;

use crate::error::AmmError;

#[account]
#[derive(InitSpace)]
pub struct Config {
    pub seed: u64,                 // Seed to be able to create different pools / configs
    pub authority: Option<Pubkey>, // Can lock/unlock the pool and collect treasury fees
    pub mint_x: Pubkey,            // Token X
    pub mint_y: Pubkey,            // Token Y
    pub fee: u16,                  // LP fee in basis points, stays in the vaults for LPs
    pub protocol_fee: u16,         // Protocol fee in basis points, sent to the treasury
    pub locked: bool,              // If the pool is locked
    pub config_bump: u8,           // Bump seed for the config account
    pub lp_bump: u8,               // Bump seed for the LP token
    pub treasury_bump: u8,         // Bump seed for the treasury PDA
}

impl Config {
    pub fn check_authority(&self, signer: &Pubkey) -> Result<()> {
        let authority = self.authority.ok_or(AmmError::NoAuthoritySet)?;
        require_keys_eq!(authority, *signer, AmmError::InvalidAuthority);
        Ok(())
    }
}
