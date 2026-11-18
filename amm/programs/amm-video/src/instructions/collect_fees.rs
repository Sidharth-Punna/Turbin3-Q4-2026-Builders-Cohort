use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token::{transfer, Mint, Token, TokenAccount, Transfer},
};

use crate::{
    constants::{CONFIG_SEED, TREASURY_SEED},
    error::AmmError,
    state::Config,
};

#[derive(Accounts)]
pub struct CollectFees<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    pub mint_x: Box<Account<'info, Mint>>,
    pub mint_y: Box<Account<'info, Mint>>,
    #[account(
        has_one = mint_x,
        has_one = mint_y,
        seeds = [CONFIG_SEED, config.seed.to_le_bytes().as_ref()],
        bump = config.config_bump,
    )]
    pub config: Box<Account<'info, Config>>,
    #[account(
        seeds = [TREASURY_SEED, config.key().as_ref()],
        bump = config.treasury_bump,
    )]
    pub treasury: SystemAccount<'info>,
    #[account(
        mut,
        associated_token::mint = mint_x,
        associated_token::authority = treasury,
    )]
    pub treasury_x: Box<Account<'info, TokenAccount>>,
    #[account(
        mut,
        associated_token::mint = mint_y,
        associated_token::authority = treasury,
    )]
    pub treasury_y: Box<Account<'info, TokenAccount>>,
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint_x,
        associated_token::authority = authority,
    )]
    pub authority_x: Box<Account<'info, TokenAccount>>,
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint_y,
        associated_token::authority = authority,
    )]
    pub authority_y: Box<Account<'info, TokenAccount>>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
    pub associated_token_program: Program<'info, AssociatedToken>,
}

impl<'info> CollectFees<'info> {
    /// Move everything in the treasury to the pool authority.
    pub fn collect_fees(&mut self) -> Result<()> {
        self.config.check_authority(&self.authority.key())?;

        let (fees_x, fees_y) = (self.treasury_x.amount, self.treasury_y.amount);
        require!(fees_x > 0 || fees_y > 0, AmmError::NoFeesToCollect);

        if fees_x > 0 {
            self.treasury_transfer(
                self.treasury_x.to_account_info(),
                self.authority_x.to_account_info(),
                fees_x,
            )?;
        }
        if fees_y > 0 {
            self.treasury_transfer(
                self.treasury_y.to_account_info(),
                self.authority_y.to_account_info(),
                fees_y,
            )?;
        }
        Ok(())
    }

    fn treasury_transfer(
        &self,
        from: AccountInfo<'info>,
        to: AccountInfo<'info>,
        amount: u64,
    ) -> Result<()> {
        let config_key = self.config.key();
        transfer(
            CpiContext::new_with_signer(
                self.token_program.key(),
                Transfer {
                    from,
                    to,
                    authority: self.treasury.to_account_info(),
                },
                &[&[
                    TREASURY_SEED,
                    config_key.as_ref(),
                    &[self.config.treasury_bump],
                ]],
            ),
            amount,
        )
    }
}
