//! LiteSVM tests for every instruction. Run `anchor build` first: the tests
//! load the compiled program from target/deploy.

use {
    amm_video::state::Config,
    anchor_lang::AccountDeserialize,
    anchor_spl::token::{Mint, TokenAccount},
    litesvm::{types::TransactionResult, LiteSVM},
    litesvm_token::{CreateAssociatedTokenAccount, CreateMint, MintTo},
    solana_keypair::Keypair,
    solana_message::{Instruction, Message, VersionedMessage},
    solana_pubkey::Pubkey,
    solana_signer::Signer,
    solana_transaction::versioned::VersionedTransaction,
};

mod cases;
mod ix_handlers;

use ix_handlers::*;

pub const SEED: u64 = 123;
pub const FEE: u16 = 30; // 0.30% of every swap, stays in the pool for LPs
pub const PROTOCOL_FEE: u16 = 10; // 0.10% of every swap, sent to the treasury

/// Every test user starts with 1,000 X and 1,000 Y (6 decimals).
pub const START_BALANCE: u64 = 1_000_000_000;

/// Liquidity added by `Env::with_liquidity`: 100 X and 200 Y for 100 LP, so 1 X = 2 Y.
pub const LIQ_LP: u64 = 100_000_000;
pub const LIQ_X: u64 = 100_000_000;
pub const LIQ_Y: u64 = 200_000_000;

const SOL: u64 = 1_000_000_000;

pub struct Env {
    pub svm: LiteSVM,
    /// Mint authority of X and Y, and the pool authority.
    pub admin: Keypair,
    pub pool: Pool,
}

impl Env {
    /// Two fresh mints and the pool's addresses. The pool is not created yet.
    pub fn new() -> Self {
        let mut svm = LiteSVM::new();
        svm.add_program(
            amm_video::id(),
            include_bytes!("../../../target/deploy/amm_video.so"),
        )
        .unwrap();

        let admin = Keypair::new();
        svm.airdrop(&admin.pubkey(), 10 * SOL).unwrap();

        let mint_x = CreateMint::new(&mut svm, &admin)
            .decimals(6)
            .authority(&admin.pubkey())
            .send()
            .unwrap();
        let mint_y = CreateMint::new(&mut svm, &admin)
            .decimals(6)
            .authority(&admin.pubkey())
            .send()
            .unwrap();

        let pool = Pool::new(SEED, mint_x, mint_y);
        Self { svm, admin, pool }
    }

    /// A pool with the default fees and `admin` as its authority, but no liquidity.
    pub fn with_pool() -> Self {
        let mut env = Self::new();
        let ix = initialize_ix(
            &env.pool,
            &env.admin.pubkey(),
            FEE,
            PROTOCOL_FEE,
            Some(env.admin.pubkey()),
        );
        env.send_as_admin(&[ix]).unwrap();
        env
    }

    /// A pool holding `LIQ_X` and `LIQ_Y`, and the user who deposited them.
    pub fn with_liquidity() -> (Self, Keypair) {
        let mut env = Self::with_pool();
        let lp = env.user();
        let ix = deposit_ix(&env.pool, &lp.pubkey(), LIQ_LP, LIQ_X, LIQ_Y);
        env.send(&[ix], &lp).unwrap();
        (env, lp)
    }

    /// A new wallet with SOL but no token accounts.
    pub fn wallet(&mut self) -> Keypair {
        let wallet = Keypair::new();
        self.svm.airdrop(&wallet.pubkey(), 10 * SOL).unwrap();
        wallet
    }

    /// A new wallet with SOL and `START_BALANCE` of both X and Y.
    pub fn user(&mut self) -> Keypair {
        let user = self.wallet();
        let (mint_x, mint_y) = (self.pool.mint_x, self.pool.mint_y);
        self.mint_tokens(&user.pubkey(), &mint_x, START_BALANCE);
        self.mint_tokens(&user.pubkey(), &mint_y, START_BALANCE);
        user
    }

    /// Create `owner`'s associated token account for `mint`.
    pub fn create_token_account(&mut self, owner: &Pubkey, mint: &Pubkey) -> Pubkey {
        CreateAssociatedTokenAccount::new(&mut self.svm, &self.admin, mint)
            .owner(owner)
            .send()
            .unwrap()
    }

    /// Create `owner`'s token account for X or Y and mint `amount` into it.
    pub fn mint_tokens(&mut self, owner: &Pubkey, mint: &Pubkey, amount: u64) {
        let account = self.create_token_account(owner, mint);
        MintTo::new(&mut self.svm, &self.admin, mint, &account, amount)
            .send()
            .unwrap();
    }

    pub fn send(&mut self, ixs: &[Instruction], signer: &Keypair) -> TransactionResult {
        send_tx(&mut self.svm, ixs, signer)
    }

    pub fn send_as_admin(&mut self, ixs: &[Instruction]) -> TransactionResult {
        send_tx(&mut self.svm, ixs, &self.admin)
    }

    pub fn exists(&self, address: &Pubkey) -> bool {
        self.svm
            .get_account(address)
            .is_some_and(|a| a.lamports > 0)
    }

    /// Balance of a token account, or 0 if it does not exist.
    pub fn balance(&self, token_account: &Pubkey) -> u64 {
        self.token_account(token_account).map_or(0, |a| a.amount)
    }

    /// Balance of `owner`'s associated token account for `mint`.
    pub fn balance_of(&self, owner: &Pubkey, mint: &Pubkey) -> u64 {
        self.balance(&ata(owner, mint))
    }

    pub fn token_account(&self, address: &Pubkey) -> Option<TokenAccount> {
        let account = self.svm.get_account(address)?;
        Some(TokenAccount::try_deserialize(&mut account.data.as_slice()).unwrap())
    }

    pub fn mint(&self, address: &Pubkey) -> Mint {
        let account = self.svm.get_account(address).unwrap();
        Mint::try_deserialize(&mut account.data.as_slice()).unwrap()
    }

    pub fn config(&self) -> Config {
        let account = self.svm.get_account(&self.pool.config).unwrap();
        Config::try_deserialize(&mut account.data.as_slice()).unwrap()
    }

    pub fn lp_supply(&self) -> u64 {
        self.mint(&self.pool.mint_lp).supply
    }

    /// Vault balances (x, y).
    pub fn reserves(&self) -> (u64, u64) {
        (
            self.balance(&self.pool.vault_x),
            self.balance(&self.pool.vault_y),
        )
    }
}

fn send_tx(svm: &mut LiteSVM, ixs: &[Instruction], signer: &Keypair) -> TransactionResult {
    // A fresh blockhash keeps identical transactions from being rejected as duplicates.
    svm.expire_blockhash();
    let blockhash = svm.latest_blockhash();
    let msg = Message::new_with_blockhash(ixs, Some(&signer.pubkey()), &blockhash);
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &[signer]).unwrap();
    svm.send_transaction(tx)
}

/// Assert that the transaction failed with the given Anchor error, e.g. "SlippageExceeded".
#[track_caller]
pub fn assert_error(result: TransactionResult, error_name: &str) {
    let failed = match result {
        Ok(_) => panic!("expected {error_name}, but the transaction succeeded"),
        Err(failed) => failed,
    };
    let needle = format!("Error Code: {error_name}.");
    assert!(
        failed.meta.logs.iter().any(|log| log.contains(&needle)),
        "expected {error_name}, got {:?}\nlogs: {:#?}",
        failed.err,
        failed.meta.logs
    );
}
