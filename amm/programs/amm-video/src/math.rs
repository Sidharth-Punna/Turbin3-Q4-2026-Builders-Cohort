//! Constant product (x * y = k) math. Every division rounds in favour of the
//! pool, so deposits, withdrawals and swaps can never shrink k.

use anchor_lang::prelude::*;

use crate::{constants::BPS_DENOMINATOR, error::AmmError};

/// `a * b / c`, rounded down.
fn mul_div_floor(a: u64, b: u64, c: u64) -> Result<u64> {
    require!(c > 0, AmmError::NoLiquidityInPool);
    let result = (a as u128) * (b as u128) / (c as u128);
    u64::try_from(result).map_err(|_| error!(AmmError::Overflow))
}

/// `a * b / c`, rounded up.
fn mul_div_ceil(a: u64, b: u64, c: u64) -> Result<u64> {
    require!(c > 0, AmmError::NoLiquidityInPool);
    let result = ((a as u128) * (b as u128)).div_ceil(c as u128);
    u64::try_from(result).map_err(|_| error!(AmmError::Overflow))
}

/// Tokens a user must add to mint `lp_amount` LP tokens, rounded up.
pub fn deposit_amounts(
    vault_x: u64,
    vault_y: u64,
    lp_supply: u64,
    lp_amount: u64,
) -> Result<(u64, u64)> {
    Ok((
        mul_div_ceil(vault_x, lp_amount, lp_supply)?,
        mul_div_ceil(vault_y, lp_amount, lp_supply)?,
    ))
}

/// Tokens a user gets back for burning `lp_amount` LP tokens, rounded down.
pub fn withdraw_amounts(
    vault_x: u64,
    vault_y: u64,
    lp_supply: u64,
    lp_amount: u64,
) -> Result<(u64, u64)> {
    require!(lp_amount <= lp_supply, AmmError::InsufficientBalance);
    Ok((
        mul_div_floor(vault_x, lp_amount, lp_supply)?,
        mul_div_floor(vault_y, lp_amount, lp_supply)?,
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub struct SwapQuote {
    /// Tokens the user receives.
    pub amount_out: u64,
    /// Part of the input that stays in the vault for LPs.
    pub lp_fee: u64,
    /// Part of the input sent to the treasury.
    pub protocol_fee: u64,
}

/// Quote a swap of `amount_in` against the reserves. Both fees are taken from
/// the input; only what is left after fees moves the price.
pub fn swap_quote(
    reserve_in: u64,
    reserve_out: u64,
    amount_in: u64,
    fee_bps: u16,
    protocol_fee_bps: u16,
) -> Result<SwapQuote> {
    require!(
        reserve_in > 0 && reserve_out > 0,
        AmmError::NoLiquidityInPool
    );

    let protocol_fee = mul_div_floor(amount_in, protocol_fee_bps as u64, BPS_DENOMINATOR)?;
    let lp_fee = mul_div_floor(amount_in, fee_bps as u64, BPS_DENOMINATOR)?;
    let amount_in_after_fees = amount_in
        .checked_sub(protocol_fee)
        .and_then(|amount| amount.checked_sub(lp_fee))
        .ok_or(AmmError::Underflow)?;

    // (reserve_in + in) * (reserve_out - out) = reserve_in * reserve_out
    let new_reserve_in = reserve_in
        .checked_add(amount_in_after_fees)
        .ok_or(AmmError::Overflow)?;
    let amount_out = mul_div_floor(reserve_out, amount_in_after_fees, new_reserve_in)?;

    Ok(SwapQuote {
        amount_out,
        lp_fee,
        protocol_fee,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deposit_rounds_up_and_withdraw_rounds_down() {
        // 10 tokens of each backed by 3 LP: 1 LP is worth 3.33 tokens.
        assert_eq!(deposit_amounts(10, 10, 3, 1).unwrap(), (4, 4));
        assert_eq!(withdraw_amounts(10, 10, 3, 1).unwrap(), (3, 3));
    }

    #[test]
    fn withdraw_cannot_exceed_supply() {
        assert!(withdraw_amounts(10, 10, 3, 4).is_err());
    }

    #[test]
    fn swap_quote_matches_constant_product_with_fees() {
        let quote = swap_quote(100_000_000, 200_000_000, 10_000_000, 30, 10).unwrap();
        assert_eq!(quote.protocol_fee, 10_000);
        assert_eq!(quote.lp_fee, 30_000);
        // 200_000_000 * 9_960_000 / 109_960_000, rounded down
        assert_eq!(quote.amount_out, 18_115_678);
    }

    #[test]
    fn swap_never_decreases_k() {
        let (x, y) = (1_000_003u64, 7_000_019u64);
        for amount_in in [1, 7, 999, 123_456, 5_000_000] {
            let quote = swap_quote(x, y, amount_in, 30, 10).unwrap();
            let k_before = x as u128 * y as u128;
            let k_after =
                (x + amount_in - quote.protocol_fee) as u128 * (y - quote.amount_out) as u128;
            assert!(k_after >= k_before);
        }
    }

    #[test]
    fn swap_quote_needs_liquidity() {
        assert!(swap_quote(0, 100, 10, 30, 10).is_err());
    }
}
