use anchor_lang::prelude::*;

#[error_code]
pub enum AmmError {
    #[msg("Total fee must be below 10,000 basis points (100%).")]
    InvalidFee,
    #[msg("Mint X and mint Y must be different.")]
    IdenticalMints,
    #[msg("This pool is locked.")]
    PoolLocked,
    #[msg("Slippage exceeded.")]
    SlippageExceeded,
    #[msg("Overflow detected.")]
    Overflow,
    #[msg("Underflow detected.")]
    Underflow,
    #[msg("No liquidity in pool.")]
    NoLiquidityInPool,
    #[msg("Invalid update authority.")]
    InvalidAuthority,
    #[msg("No update authority set.")]
    NoAuthoritySet,
    #[msg("Invalid amount.")]
    InvalidAmount,
    #[msg("Insufficient balance.")]
    InsufficientBalance,
    #[msg("Swap would return zero tokens.")]
    ZeroAmountOut,
    #[msg("No fees to collect.")]
    NoFeesToCollect,
}
