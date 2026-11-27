//! A payment agent for the stablecoin.
//!
//! A customer sets up a mandate that names an operator and a recipient, then
//! approves the mandate as the delegate of their token account for some
//! allowance. From then on the operator can send tokens from the customer to
//! that recipient, up to the allowance, without the customer signing again.

// Clippy raises this inside the code that `#[program]` generates.
#![allow(clippy::diverging_sub_expression)]

use {
    anchor_lang::{prelude::*, solana_program::program::invoke_signed},
    anchor_spl::token_interface::{Mint, TokenAccount},
    spl_token_2022_interface::{
        extension::{
            transfer_fee::{instruction::transfer_checked_with_fee, TransferFeeConfig},
            BaseStateWithExtensions, StateWithExtensions,
        },
        state::Mint as MintState,
    },
};

declare_id!("8KTeTQdNvkLaPF3wyRpQx8oS1VxNykpii7n5MR43UcL9");

pub const MANDATE_SEED: &[u8] = b"mandate";

#[program]
pub mod payment_agent {
    use super::*;

    /// The customer names who may move their tokens and where to. This moves
    /// nothing and grants nothing: the customer still has to approve the
    /// mandate as their account's delegate, directly with Token-2022.
    pub fn create_mandate(ctx: Context<CreateMandate>, operator: Pubkey) -> Result<()> {
        ctx.accounts.mandate.set_inner(Mandate {
            operator,
            source: ctx.accounts.source.key(),
            destination: ctx.accounts.destination.key(),
            bump: ctx.bumps.mandate,
        });
        Ok(())
    }

    /// The operator sends `amount` from the customer to the mandate's
    /// recipient. The mandate signs as the delegate of the customer's account.
    pub fn execute(ctx: Context<Execute>, amount: u64) -> Result<()> {
        let source = ctx.accounts.source.key();
        let seeds: &[&[u8]] = &[MANDATE_SEED, source.as_ref(), &[ctx.accounts.mandate.bump]];
        transfer(
            &ctx.accounts.source,
            &ctx.accounts.mint,
            &ctx.accounts.destination,
            ctx.accounts.mandate.to_account_info(),
            amount,
            &[seeds],
        )
    }

    /// Sends `amount` with the customer's own signature passed through the
    /// program. It is here for contrast: this is the path CPI Guard closes,
    /// while `execute` keeps working.
    pub fn transfer_as_owner(ctx: Context<TransferAsOwner>, amount: u64) -> Result<()> {
        transfer(
            &ctx.accounts.source,
            &ctx.accounts.mint,
            &ctx.accounts.destination,
            ctx.accounts.owner.to_account_info(),
            amount,
            &[],
        )
    }
}

/// A `TransferCheckedWithFee` signed by `authority`, paying the fee the mint
/// charges in the current epoch.
fn transfer<'info>(
    source: &InterfaceAccount<'info, TokenAccount>,
    mint: &InterfaceAccount<'info, Mint>,
    destination: &InterfaceAccount<'info, TokenAccount>,
    authority: AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mint_info = mint.to_account_info();
    let fee = {
        let data = mint_info.try_borrow_data()?;
        StateWithExtensions::<MintState>::unpack(&data)?
            .get_extension::<TransferFeeConfig>()?
            .calculate_epoch_fee(Clock::get()?.epoch, amount)
            .ok_or(ProgramError::ArithmeticOverflow)?
    };

    let instruction = transfer_checked_with_fee(
        &spl_token_2022_interface::ID,
        &source.key(),
        &mint.key(),
        &destination.key(),
        authority.key,
        &[],
        amount,
        mint.decimals,
        fee,
    )?;
    invoke_signed(
        &instruction,
        &[
            source.to_account_info(),
            mint_info,
            destination.to_account_info(),
            authority,
        ],
        signer_seeds,
    )?;
    Ok(())
}

/// A standing instruction on one token account.
#[account]
#[derive(InitSpace)]
pub struct Mandate {
    /// The only key that can execute the mandate.
    pub operator: Pubkey,
    /// The customer's token account.
    pub source: Pubkey,
    /// The only token account the mandate can pay.
    pub destination: Pubkey,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct CreateMandate<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(token::authority = owner)]
    pub source: InterfaceAccount<'info, TokenAccount>,
    #[account(token::mint = source.mint)]
    pub destination: InterfaceAccount<'info, TokenAccount>,
    #[account(
        init,
        payer = owner,
        space = 8 + Mandate::INIT_SPACE,
        seeds = [MANDATE_SEED, source.key().as_ref()],
        bump,
    )]
    pub mandate: Account<'info, Mandate>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Execute<'info> {
    pub operator: Signer<'info>,
    #[account(
        has_one = operator,
        has_one = source,
        has_one = destination,
        seeds = [MANDATE_SEED, source.key().as_ref()],
        bump = mandate.bump,
    )]
    pub mandate: Account<'info, Mandate>,
    #[account(mut)]
    pub source: InterfaceAccount<'info, TokenAccount>,
    #[account(address = source.mint)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut)]
    pub destination: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: The address is the Token-2022 program.
    #[account(address = spl_token_2022_interface::ID)]
    pub token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct TransferAsOwner<'info> {
    pub owner: Signer<'info>,
    #[account(mut, token::authority = owner)]
    pub source: InterfaceAccount<'info, TokenAccount>,
    #[account(address = source.mint)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut)]
    pub destination: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: The address is the Token-2022 program.
    #[account(address = spl_token_2022_interface::ID)]
    pub token_program: UncheckedAccount<'info>,
}
