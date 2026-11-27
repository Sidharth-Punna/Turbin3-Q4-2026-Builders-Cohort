//! LiteSVM harness shared by every integration test.
//!
//! Each file under `tests/` compiles this module on its own, so a helper
//! that one file doesn't call would otherwise warn as dead code.
#![allow(dead_code)]
// `send` returns LiteSVM's own result type, whose error carries the logs.
#![allow(clippy::result_large_err)]

use {
    litesvm::{types::TransactionResult, LiteSVM},
    solana_clock::Clock,
    solana_instruction::{error::InstructionError, Instruction},
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_transaction::Transaction,
    solana_transaction_error::TransactionError,
    spl_associated_token_account_interface::{
        address::get_associated_token_address_with_program_id,
        instruction::create_associated_token_account,
    },
    spl_token_2022_interface::{error::TokenError, instruction::mint_to},
    stablecoin::{
        kyc::thaw_after_kyc,
        mint::MintConfig,
        state::{read_mint, read_token_account, MintInfo, TokenAccountInfo},
        TOKEN_2022_PROGRAM_ID,
    },
};

pub const LAMPORTS_PER_SOL: u64 = 1_000_000_000;

pub const DECIMALS: u8 = 6;
/// 0.5% of every transfer.
pub const FEE_BASIS_POINTS: u16 = 50;
/// The fee on one transfer never passes 5 tokens.
pub const MAXIMUM_FEE: u64 = 5_000_000;
pub const NAME: &str = "Remit USD";
pub const SYMBOL: &str = "RUSD";
pub const URI: &str = "https://example.com/rusd.json";

/// A fresh validator and a funded fee payer.
///
/// LiteSVM ships with Token-2022, the associated token account program and
/// the ZK ElGamal proof program already loaded.
pub fn setup() -> (LiteSVM, Keypair) {
    let mut svm = LiteSVM::new();
    let payer = funded_keypair(&mut svm);
    (svm, payer)
}

/// A new keypair holding 10 SOL.
pub fn funded_keypair(svm: &mut LiteSVM) -> Keypair {
    let keypair = Keypair::new();
    svm.airdrop(&keypair.pubkey(), 10 * LAMPORTS_PER_SOL)
        .expect("airdrop");
    keypair
}

/// Sends `instructions` as one transaction. `payer` pays the fee and signs.
/// `extra_signers` are the other required signers and must not repeat
/// `payer`.
pub fn send(
    svm: &mut LiteSVM,
    payer: &Keypair,
    extra_signers: &[&Keypair],
    instructions: &[Instruction],
) -> TransactionResult {
    let mut signers = vec![payer];
    signers.extend_from_slice(extra_signers);
    let transaction = Transaction::new_signed_with_payer(
        instructions,
        Some(&payer.pubkey()),
        &signers,
        svm.latest_blockhash(),
    );
    let result = svm.send_transaction(transaction);
    // A new blockhash lets a test send the same instructions twice.
    svm.expire_blockhash();
    result
}

/// Moves the clock to `epoch`. Token-2022 picks the transfer fee by epoch.
pub fn set_epoch(svm: &mut LiteSVM, epoch: u64) {
    let mut clock: Clock = svm.get_sysvar();
    clock.epoch = epoch;
    svm.set_sysvar(&clock);
}

/// The issuer's keys, one per role, so a test can tell the roles apart.
pub struct Issuer {
    pub mint_authority: Keypair,
    pub freeze_authority: Keypair,
    pub transfer_fee_authority: Keypair,
    pub withdraw_withheld_authority: Keypair,
    pub close_authority: Keypair,
    pub metadata_authority: Keypair,
}

impl Issuer {
    pub fn generate() -> Self {
        Self {
            mint_authority: Keypair::new(),
            freeze_authority: Keypair::new(),
            transfer_fee_authority: Keypair::new(),
            withdraw_withheld_authority: Keypair::new(),
            close_authority: Keypair::new(),
            metadata_authority: Keypair::new(),
        }
    }

    pub fn mint_config(&self) -> MintConfig {
        MintConfig {
            decimals: DECIMALS,
            mint_authority: self.mint_authority.pubkey(),
            freeze_authority: self.freeze_authority.pubkey(),
            transfer_fee_authority: self.transfer_fee_authority.pubkey(),
            withdraw_withheld_authority: self.withdraw_withheld_authority.pubkey(),
            transfer_fee_basis_points: FEE_BASIS_POINTS,
            maximum_fee: MAXIMUM_FEE,
            close_authority: self.close_authority.pubkey(),
            metadata_authority: self.metadata_authority.pubkey(),
            name: NAME.to_string(),
            symbol: SYMBOL.to_string(),
            uri: URI.to_string(),
        }
    }
}

/// Creates the stablecoin mint and returns its address.
pub fn create_mint(svm: &mut LiteSVM, payer: &Keypair, issuer: &Issuer) -> Pubkey {
    let mint = Keypair::new();
    let instructions = stablecoin::mint::create_mint(
        &payer.pubkey(),
        &mint.pubkey(),
        &issuer.mint_config(),
        &svm.get_sysvar::<Rent>(),
    )
    .unwrap();
    send(svm, payer, &[&mint, &issuer.mint_authority], &instructions).unwrap();
    mint.pubkey()
}

/// One whole token in base units.
pub const TOKEN: u64 = 10u64.pow(DECIMALS as u32);

/// Creates `owner`'s associated token account. It starts frozen.
pub fn create_token_account(
    svm: &mut LiteSVM,
    payer: &Keypair,
    mint: &Pubkey,
    owner: &Pubkey,
) -> Pubkey {
    let create =
        create_associated_token_account(&payer.pubkey(), owner, mint, &TOKEN_2022_PROGRAM_ID);
    send(svm, payer, &[], &[create]).unwrap();
    get_associated_token_address_with_program_id(owner, mint, &TOKEN_2022_PROGRAM_ID)
}

/// Creates `owner`'s token account and thaws it, as if they had passed KYC.
pub fn create_thawed_token_account(
    svm: &mut LiteSVM,
    payer: &Keypair,
    issuer: &Issuer,
    mint: &Pubkey,
    owner: &Pubkey,
) -> Pubkey {
    let account = create_token_account(svm, payer, mint, owner);
    let thaw = thaw_after_kyc(mint, &account, &issuer.freeze_authority.pubkey()).unwrap();
    send(svm, payer, &[&issuer.freeze_authority], &[thaw]).unwrap();
    account
}

/// Mints `amount` base units to `account`.
pub fn mint_tokens(
    svm: &mut LiteSVM,
    payer: &Keypair,
    issuer: &Issuer,
    mint: &Pubkey,
    account: &Pubkey,
    amount: u64,
) {
    let mint_to = mint_to(
        &TOKEN_2022_PROGRAM_ID,
        mint,
        account,
        &issuer.mint_authority.pubkey(),
        &[],
        amount,
    )
    .unwrap();
    send(svm, payer, &[&issuer.mint_authority], &[mint_to]).unwrap();
}

/// Reads the mint from the chain.
pub fn mint_info(svm: &LiteSVM, mint: &Pubkey) -> MintInfo {
    read_mint(&svm.get_account(mint).unwrap().data).unwrap()
}

/// Reads a token account from the chain.
pub fn token_account(svm: &LiteSVM, account: &Pubkey) -> TokenAccountInfo {
    read_token_account(&svm.get_account(account).unwrap().data).unwrap()
}

/// The spendable balance of a token account, in base units.
pub fn balance(svm: &LiteSVM, account: &Pubkey) -> u64 {
    token_account(svm, account).amount
}

/// The transfer fees withheld on a token account, in base units.
pub fn withheld_fee(svm: &LiteSVM, account: &Pubkey) -> u64 {
    token_account(svm, account).withheld_fee
}

/// The cluster's current epoch.
pub fn epoch(svm: &LiteSVM) -> u64 {
    svm.get_sysvar::<Clock>().epoch
}

/// What a transaction fails with when its first instruction hits `error`.
pub fn token_error(error: TokenError) -> TransactionError {
    TransactionError::InstructionError(0, InstructionError::Custom(error as u32))
}
