use anchor_lang::prelude::*;
use anchor_spl::{token_interface::{Mint, TokenInterface, TokenAccount}, associated_token::AssociatedToken};
use mpl_core::{
    ID as MPL_CORE_ID,
    accounts::BaseAssetV1,
    fetch_plugin,
    instructions::{RemovePluginV1CpiBuilder, UpdatePluginV1CpiBuilder},
    types::{Attributes, BurnDelegate, FreezeDelegate, Plugin, PluginType}
};
use crate::constants::{LAST_CLAIMED_AT, STAKED, STAKED_AT};
use crate::state::Config;
use crate::errors::StakingError;
use crate::utils::{adjust_total_staked, attribute_value, full_days_since, mint_rewards, parse_timestamp, set_attribute, verify_asset};

#[derive(Accounts)]
pub struct Unstake<'info> {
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
impl<'info> Unstake<'info> {
    pub fn unstake(&mut self, bumps: &UnstakeBumps) -> Result<()> {

        verify_asset(&self.nft, &self.collection, &self.update_authority.key(), &self.user.key())?;

        // Signer seeds for the update authority
        let collection_key = self.collection.key();
        let signer_seeds = &[
            b"update_authority",
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];

        let current_timestamp = Clock::get()?.unix_timestamp;

        let (_, attributes, _) = fetch_plugin::<BaseAssetV1, Attributes>(&self.nft.to_account_info(), PluginType::Attributes)
            .map_err(|_| StakingError::NotStaked)?;
        let mut attribute_list = attributes.attribute_list;
        require!(attribute_value(&attribute_list, STAKED) == Some("true"), StakingError::NotStaked);

        // The freeze period counts from 'staked_at'; rewards count from the last claim
        let staked_at = parse_timestamp(attribute_value(&attribute_list, STAKED_AT))?;
        let last_claimed_at = parse_timestamp(
            attribute_value(&attribute_list, LAST_CLAIMED_AT).or(attribute_value(&attribute_list, STAKED_AT))
        )?;

        let staked_time_days = full_days_since(staked_at, current_timestamp)?;
        require!(staked_time_days > 0, StakingError::FreezePeriodNotElapsed);
        require!(staked_time_days >= self.config.freeze_period as i64, StakingError::FreezePeriodNotElapsed);

        let unclaimed_days = full_days_since(last_claimed_at, current_timestamp)?;

        // Update the NFT attributes with reset values
        set_attribute(&mut attribute_list, STAKED, "false".to_string());
        set_attribute(&mut attribute_list, STAKED_AT, "0".to_string());
        set_attribute(&mut attribute_list, LAST_CLAIMED_AT, "0".to_string());
        UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .plugin(Plugin::Attributes( Attributes { attribute_list }))
            .invoke_signed(&[signer_seeds])?;

        // Unfreeze the NFT (Thaw the asset)
        UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .plugin(Plugin::FreezeDelegate(FreezeDelegate { frozen: false }))
            .invoke_signed(&[signer_seeds])?;

        // Remove the BurnDelegate that stake added: once unstaked, only the owner can burn the NFT
        if fetch_plugin::<BaseAssetV1, BurnDelegate>(&self.nft.to_account_info(), PluginType::BurnDelegate).is_ok() {
            RemovePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                .asset(&self.nft.to_account_info())
                .collection(Some(&self.collection.to_account_info()))
                .payer(&self.user.to_account_info())
                .authority(Some(&self.user.to_account_info()))
                .system_program(&self.system_program.to_account_info())
                .plugin_type(PluginType::BurnDelegate)
                .invoke()?;
        }

        adjust_total_staked(
            -1,
            &self.collection,
            &self.update_authority,
            &self.user,
            &self.system_program,
            &self.mpl_core_program,
            signer_seeds,
        )?;

        // Mint the rewards not claimed yet to the user's ATA
        mint_rewards(
            unclaimed_days as u64,
            &self.config,
            &collection_key,
            &self.rewards_mint,
            &self.user_rewards_ata,
            &self.token_program,
        )
    }
}
