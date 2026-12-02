use anchor_lang::prelude::*;
use mpl_core::{
    ID as MPL_CORE_ID,
    accounts::BaseAssetV1,
    fetch_plugin,
    instructions::{AddPluginV1CpiBuilder, UpdatePluginV1CpiBuilder},
    types::{Attributes, BurnDelegate, FreezeDelegate, Plugin, PluginAuthority, PluginType}
};
use crate::constants::{LAST_CLAIMED_AT, STAKED, STAKED_AT};
use crate::state::Config;
use crate::errors::StakingError;
use crate::utils::{adjust_total_staked, attribute_value, set_attribute, verify_asset};

#[derive(Accounts)]
pub struct Stake<'info> {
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
}
impl<'info> Stake<'info> {
    pub fn stake(&mut self, bumps: &StakeBumps) -> Result<()> {

        verify_asset(&self.nft, &self.collection, &self.update_authority.key(), &self.user.key())?;

        // Signer seeds for the update authority
        let collection_key = self.collection.key();
        let signer_seeds = &[
            b"update_authority",
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];

        let current_time = Clock::get()?.unix_timestamp.to_string();

        // Set 'staked', 'staked_at' and 'last_claimed_at', keeping any other attributes
        let existing = fetch_plugin::<BaseAssetV1, Attributes>(&self.nft.to_account_info(), PluginType::Attributes).ok();
        let has_attributes = existing.is_some();
        let mut attribute_list = existing.map(|(_, attributes, _)| attributes.attribute_list).unwrap_or_default();
        if let Some(staked) = attribute_value(&attribute_list, STAKED) {
            require!(staked == "false", StakingError::AlreadyStaked);
        }
        set_attribute(&mut attribute_list, STAKED, "true".to_string());
        set_attribute(&mut attribute_list, STAKED_AT, current_time.clone());
        set_attribute(&mut attribute_list, LAST_CLAIMED_AT, current_time);
        let attributes = Plugin::Attributes(Attributes { attribute_list });

        if has_attributes {
            UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                .asset(&self.nft.to_account_info())
                .collection(Some(&self.collection.to_account_info()))
                .payer(&self.user.to_account_info())
                .authority(Some(&self.update_authority.to_account_info()))
                .system_program(&self.system_program.to_account_info())
                .plugin(attributes)
                .invoke_signed(&[signer_seeds])?;
        } else {
            AddPluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                .asset(&self.nft.to_account_info())
                .collection(Some(&self.collection.to_account_info()))
                .payer(&self.user.to_account_info())
                .authority(Some(&self.update_authority.to_account_info()))
                .system_program(&self.system_program.to_account_info())
                .plugin(attributes)
                .init_authority(PluginAuthority::UpdateAuthority)
                .invoke_signed(&[signer_seeds])?;
        }

        // Make the update authority PDA the BurnDelegate, so burn_staked_nft can burn the NFT.
        // It's an owner-managed plugin, so the owner signs. Unstake removes it again
        match fetch_plugin::<BaseAssetV1, BurnDelegate>(&self.nft.to_account_info(), PluginType::BurnDelegate) {
            Err(_) => {
                AddPluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                    .asset(&self.nft.to_account_info())
                    .collection(Some(&self.collection.to_account_info()))
                    .payer(&self.user.to_account_info())
                    .authority(Some(&self.user.to_account_info()))
                    .system_program(&self.system_program.to_account_info())
                    .plugin(Plugin::BurnDelegate(BurnDelegate {}))
                    .init_authority(PluginAuthority::UpdateAuthority)
                    .invoke()?;
            }
            // A BurnDelegate someone else holds could burn the NFT behind the program's back
            Ok((authority, _, _)) => {
                require!(authority == PluginAuthority::UpdateAuthority, StakingError::BurnDelegateTaken);
            }
        }

        // Freeze the NFT (check if FreezeDelegate already exists from a previous stake)
        match fetch_plugin::<BaseAssetV1, FreezeDelegate>(&self.nft.to_account_info(), PluginType::FreezeDelegate) {
            Err(_) => {
                // First time staking — add FreezeDelegate plugin
                AddPluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                    .asset(&self.nft.to_account_info())
                    .collection(Some(&self.collection.to_account_info()))
                    .payer(&self.user.to_account_info())
                    .authority(Some(&self.user.to_account_info()))
                    .system_program(&self.system_program.to_account_info())
                    .plugin(Plugin::FreezeDelegate(FreezeDelegate { frozen: true }))
                    .init_authority(PluginAuthority::UpdateAuthority)
                    .invoke()?;
            }
            Ok(_) => {
                // Re-staking — FreezeDelegate exists from a previous unstake, just re-freeze
                UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
                    .asset(&self.nft.to_account_info())
                    .collection(Some(&self.collection.to_account_info()))
                    .payer(&self.user.to_account_info())
                    .authority(Some(&self.update_authority.to_account_info()))
                    .system_program(&self.system_program.to_account_info())
                    .plugin(Plugin::FreezeDelegate(FreezeDelegate { frozen: true }))
                    .invoke_signed(&[signer_seeds])?;
            }
        }

        adjust_total_staked(
            1,
            &self.collection,
            &self.update_authority,
            &self.user,
            &self.system_program,
            &self.mpl_core_program,
            signer_seeds,
        )?;

        Ok(())
    }
}
