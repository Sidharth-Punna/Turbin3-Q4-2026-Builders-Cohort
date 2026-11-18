use anchor_lang::prelude::*;

use crate::{constants::CONFIG_SEED, state::Config};

/// Accounts for `lock` and `unlock`.
#[derive(Accounts)]
pub struct Update<'info> {
    pub authority: Signer<'info>,
    #[account(
        mut,
        seeds = [CONFIG_SEED, config.seed.to_le_bytes().as_ref()],
        bump = config.config_bump,
    )]
    pub config: Account<'info, Config>,
}

impl<'info> Update<'info> {
    /// A locked pool rejects deposits, withdrawals and swaps.
    pub fn set_locked(&mut self, locked: bool) -> Result<()> {
        self.config.check_authority(&self.authority.key())?;
        self.config.locked = locked;
        Ok(())
    }
}
