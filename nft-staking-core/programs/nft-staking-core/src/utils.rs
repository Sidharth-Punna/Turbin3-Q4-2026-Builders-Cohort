use anchor_lang::prelude::*;
use anchor_spl::token_interface::{mint_to_checked, Mint, MintToChecked, TokenAccount, TokenInterface};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    fetch_plugin,
    instructions::{AddCollectionPluginV1CpiBuilder, UpdateCollectionPluginV1CpiBuilder},
    types::{Attribute, Attributes, Plugin, PluginAuthority, PluginType, UpdateAuthority},
};
use crate::constants::{SECONDS_PER_DAY, TOTAL_STAKED};
use crate::errors::StakingError;
use crate::state::Config;

/// Checks that `user` owns the NFT, that the NFT belongs to `collection`,
/// and that the collection is run by this program's update authority PDA.
pub fn verify_asset(
    nft: &AccountInfo,
    collection: &AccountInfo,
    update_authority: &Pubkey,
    user: &Pubkey,
) -> Result<()> {
    let base_asset = BaseAssetV1::try_from(nft)?;
    require!(base_asset.owner == *user, StakingError::InvalidOwner);
    require!(base_asset.update_authority == UpdateAuthority::Collection(collection.key()), StakingError::InvalidAuthority);
    let base_collection = BaseCollectionV1::try_from(collection)?;
    require!(base_collection.update_authority == *update_authority, StakingError::InvalidAuthority);
    Ok(())
}

pub fn attribute_value<'a>(attributes: &'a [Attribute], key: &str) -> Option<&'a str> {
    attributes.iter().find(|a| a.key == key).map(|a| a.value.as_str())
}

/// Sets `key` to `value`, adding the attribute if it isn't there yet.
pub fn set_attribute(attributes: &mut Vec<Attribute>, key: &str, value: String) {
    match attributes.iter_mut().find(|a| a.key == key) {
        Some(attribute) => attribute.value = value,
        None => attributes.push(Attribute { key: key.to_string(), value }),
    }
}

pub fn parse_timestamp(value: Option<&str>) -> Result<i64> {
    value
        .ok_or(StakingError::InvalidTimestamp)?
        .parse::<i64>()
        .map_err(|_| StakingError::InvalidTimestamp.into())
}

/// Whole days from `since` to `now`.
pub fn full_days_since(since: i64, now: i64) -> Result<i64> {
    let elapsed = now.checked_sub(since).ok_or(StakingError::InvalidTimestamp)?;
    require!(elapsed >= 0, StakingError::InvalidTimestamp);
    Ok(elapsed / SECONDS_PER_DAY)
}

/// Mints `days * points_per_stake` reward tokens, signed by the config PDA.
pub fn mint_rewards<'info>(
    days: u64,
    config: &Account<'info, Config>,
    collection: &Pubkey,
    rewards_mint: &InterfaceAccount<'info, Mint>,
    to: &InterfaceAccount<'info, TokenAccount>,
    token_program: &Interface<'info, TokenInterface>,
) -> Result<()> {
    let amount = days
        .checked_mul(config.points_per_stake as u64)
        .ok_or(StakingError::Overflow)?;
    if amount == 0 {
        return Ok(());
    }

    let bump = [config.config_bump];
    let config_seeds: &[&[u8]] = &[b"config", collection.as_ref(), &bump];
    let signer_seeds = &[config_seeds];
    let cpi_accounts = MintToChecked {
        mint: rewards_mint.to_account_info(),
        to: to.to_account_info(),
        authority: config.to_account_info(),
    };
    let cpi_ctx = CpiContext::new_with_signer(token_program.to_account_info(), cpi_accounts, signer_seeds);
    mint_to_checked(cpi_ctx, amount, rewards_mint.decimals)
}

/// Adds `delta` (+1 on stake, -1 on unstake or burn) to the collection's
/// "total_staked" attribute, keeping any other collection attributes.
pub fn adjust_total_staked<'info>(
    delta: i64,
    collection: &AccountInfo<'info>,
    update_authority: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    mpl_core_program: &AccountInfo<'info>,
    signer_seeds: &[&[u8]],
) -> Result<()> {
    let existing = fetch_plugin::<BaseCollectionV1, Attributes>(collection, PluginType::Attributes).ok();
    let has_attributes = existing.is_some();
    let mut attribute_list = existing.map(|(_, attributes, _)| attributes.attribute_list).unwrap_or_default();

    let total_staked = match attribute_value(&attribute_list, TOTAL_STAKED) {
        Some(value) => value.parse::<u64>().map_err(|_| StakingError::InvalidTotalStaked)?,
        None => 0,
    };
    // Saturating, so a counter that was never set can't block an unstake
    let total_staked = total_staked.saturating_add_signed(delta);
    set_attribute(&mut attribute_list, TOTAL_STAKED, total_staked.to_string());
    let plugin = Plugin::Attributes(Attributes { attribute_list });

    // The collection's update authority is the PDA, and so is the plugin's authority
    if has_attributes {
        UpdateCollectionPluginV1CpiBuilder::new(mpl_core_program)
            .collection(collection)
            .payer(payer)
            .authority(Some(update_authority))
            .system_program(system_program)
            .plugin(plugin)
            .invoke_signed(&[signer_seeds])?;
    } else {
        AddCollectionPluginV1CpiBuilder::new(mpl_core_program)
            .collection(collection)
            .payer(payer)
            .authority(Some(update_authority))
            .system_program(system_program)
            .plugin(plugin)
            .init_authority(PluginAuthority::UpdateAuthority)
            .invoke_signed(&[signer_seeds])?;
    }
    Ok(())
}
