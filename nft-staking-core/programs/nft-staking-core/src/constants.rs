pub const SECONDS_PER_DAY: i64 = 86400;

// burn_staked_nft pays this many days of rewards on top of the unclaimed ones
pub const BURN_BONUS_DAYS: u64 = 100;

// Attributes kept on each staked NFT
pub const STAKED: &str = "staked";
pub const STAKED_AT: &str = "staked_at";
pub const LAST_CLAIMED_AT: &str = "last_claimed_at";

// Attribute kept on the collection
pub const TOTAL_STAKED: &str = "total_staked";
