//! Client library for a Token-2022 remittance stablecoin.
//!
//! Everything here builds instructions or reads account state. Nothing
//! talks to a cluster, so the same code runs against LiteSVM in the tests
//! and against an RPC node from a real client.

pub mod confidential;
pub mod kyc;
pub mod mint;
pub mod state;
pub mod transfer;

pub use spl_token_2022_interface::ID as TOKEN_2022_PROGRAM_ID;
