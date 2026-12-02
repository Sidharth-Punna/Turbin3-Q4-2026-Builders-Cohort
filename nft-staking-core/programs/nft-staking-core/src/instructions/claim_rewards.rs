use anchor_lang::prelude::*;
use anchor_spl::{token_interface::{Mint, TokenInterface, TokenAccount}, associated_token::AssociatedToken};
use mpl_core::{
    ID as MPL_CORE_ID,
    accounts::BaseAssetV1,
    fetch_plugin,
    instructions::UpdatePluginV1CpiBuilder,
    types::{Attributes, Plugin, PluginType}
};
use crate::constants::{LAST_CLAIMED_AT, SECONDS_PER_DAY, STAKED, STAKED_AT};
use crate::state::Config;
use crate::errors::StakingError;
use crate::utils::{attribute_value, full_days_since, mint_rewards, parse_timestamp, set_attribute, verify_asset};

#[derive(Accounts)]
pub struct ClaimRewards<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    /// CHECK: PDA Update authority
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump
    )]
    pub update_authority: UncheckedAccount<'info>,
    #[account(
        seeds = [b"config", collection.key().as_ref()],
        bump = config.config_bump
    )]
    pub config: Account<'info, Config>,
    #[account(
        mut,
        seeds = [b"rewards", config.key().as_ref()],
        bump = config.rewards_bump
    )]
    pub rewards_mint: InterfaceAccount<'info, Mint>,
    #[account(
        init_if_needed,
        payer = user,
        associated_token::mint = rewards_mint,
        associated_token::authority = user,
    )]
    pub user_rewards_ata: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: NFT account will be checked by the mpl core program
    #[account(mut)]
    pub nft: UncheckedAccount<'info>,
    /// CHECK: Collection account will be checked by the mpl core program
    #[account(mut)]
    pub collection: UncheckedAccount<'info>,
    /// CHECK: This is the ID of the Metaplex Core program
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
}
impl<'info> ClaimRewards<'info> {
    pub fn claim_rewards(&mut self, bumps: &ClaimRewardsBumps) -> Result<()> {

        verify_asset(&self.nft, &self.collection, &self.update_authority.key(), &self.user.key())?;

        let collection_key = self.collection.key();
        let signer_seeds = &[
            b"update_authority",
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];

        let (_, attributes, _) = fetch_plugin::<BaseAssetV1, Attributes>(&self.nft.to_account_info(), PluginType::Attributes)
            .map_err(|_| StakingError::NotStaked)?;
        let mut attribute_list = attributes.attribute_list;
        require!(attribute_value(&attribute_list, STAKED) == Some("true"), StakingError::NotStaked);

        let last_claimed_at = parse_timestamp(
            attribute_value(&attribute_list, LAST_CLAIMED_AT).or(attribute_value(&attribute_list, STAKED_AT))
        )?;
        let days = full_days_since(last_claimed_at, Clock::get()?.unix_timestamp)?;
        require!(days > 0, StakingError::NothingToClaim);

        // Move the claim point forward by whole days only, so the part of a day
        // that has passed since keeps counting towards the next claim
        let claimed_until = days
            .checked_mul(SECONDS_PER_DAY)
            .and_then(|seconds| last_claimed_at.checked_add(seconds))
            .ok_or(StakingError::Overflow)?;
        set_attribute(&mut attribute_list, LAST_CLAIMED_AT, claimed_until.to_string());

        // Only the attributes change: 'staked' stays "true" and the FreezeDelegate stays frozen
        UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .plugin(Plugin::Attributes(Attributes { attribute_list }))
            .invoke_signed(&[signer_seeds])?;

        mint_rewards(
            days as u64,
            &self.config,
            &collection_key,
            &self.rewards_mint,
            &self.user_rewards_ata,
            &self.token_program,
        )
    }
}
