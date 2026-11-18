use anchor_lang::prelude::*;

#[constant]
pub const CONFIG_SEED: &[u8] = b"config";

#[constant]
pub const LP_SEED: &[u8] = b"lp";

/// Seed of the PDA that owns the treasury token accounts.
#[constant]
pub const TREASURY_SEED: &[u8] = b"treasury";

/// Fees are in basis points: 10_000 bps = 100%.
#[constant]
pub const BPS_DENOMINATOR: u64 = 10_000;

#[constant]
pub const LP_DECIMALS: u8 = 6;
