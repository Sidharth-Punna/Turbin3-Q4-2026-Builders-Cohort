//! Task 3: mint and token account state is read through
//! `StateWithExtensions`, never through a raw unpack.

mod common;

use {
    common::{Issuer, DECIMALS, FEE_BASIS_POINTS, MAXIMUM_FEE, NAME, SYMBOL, TOKEN, URI},
    litesvm::LiteSVM,
    solana_keypair::Keypair,
    solana_program_pack::Pack,
    solana_pubkey::Pubkey,
    solana_signer::Signer,
    spl_token_2022_interface::{
        extension::ExtensionType,
        state::{Account, AccountState, Mint},
    },
    stablecoin::{
        state::{read_mint, read_token_account},
        transfer::transfer_with_fee,
    },
    std::{fs, path::Path},
};

/// A mint, and Bob's account after Alice has sent him 100 tokens.
fn mint_and_paid_account() -> (LiteSVM, Issuer, Pubkey, Keypair, Pubkey) {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_mint(&mut svm, &payer, &issuer);
    let alice = Keypair::new();
    let bob = Keypair::new();
    let alice_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &alice.pubkey());
    let bob_account =
        common::create_thawed_token_account(&mut svm, &payer, &issuer, &mint, &bob.pubkey());
    common::mint_tokens(
        &mut svm,
        &payer,
        &issuer,
        &mint,
        &alice_account,
        1_000 * TOKEN,
    );
    let transfer = transfer_with_fee(
        &svm.get_account(&mint).unwrap().data,
        common::epoch(&svm),
        &alice_account,
        &mint,
        &bob_account,
        &alice.pubkey(),
        100 * TOKEN,
    )
    .unwrap();
    common::send(&mut svm, &payer, &[&alice], &[transfer]).unwrap();
    (svm, issuer, mint, bob, bob_account)
}

#[test]
fn reads_the_mint_with_every_extension() {
    let (svm, issuer, mint, _bob, _bob_account) = mint_and_paid_account();

    let info = common::mint_info(&svm, &mint);

    assert_eq!(info.supply, 1_000 * TOKEN);
    assert_eq!(info.decimals, DECIMALS);
    assert_eq!(info.mint_authority, Some(issuer.mint_authority.pubkey()));
    assert_eq!(
        info.freeze_authority,
        Some(issuer.freeze_authority.pubkey())
    );
    assert_eq!(
        info.extensions,
        [
            ExtensionType::TransferFeeConfig,
            ExtensionType::MetadataPointer,
            ExtensionType::DefaultAccountState,
            ExtensionType::MintCloseAuthority,
            ExtensionType::TokenMetadata,
        ]
    );
    assert_eq!(
        u16::from(
            info.transfer_fee
                .newer_transfer_fee
                .transfer_fee_basis_points
        ),
        FEE_BASIS_POINTS
    );
    assert_eq!(
        u64::from(info.transfer_fee.newer_transfer_fee.maximum_fee),
        MAXIMUM_FEE
    );
    assert_eq!(info.metadata_address, Some(mint));
    assert_eq!(info.metadata.name, NAME);
    assert_eq!(info.metadata.symbol, SYMBOL);
    assert_eq!(info.metadata.uri, URI);
    assert_eq!(info.default_account_state, AccountState::Frozen);
    assert_eq!(info.close_authority, Some(issuer.close_authority.pubkey()));
}

#[test]
fn reads_a_token_account_with_its_withheld_fee() {
    let (svm, _issuer, mint, bob, bob_account) = mint_and_paid_account();

    let info = common::token_account(&svm, &bob_account);

    assert_eq!(info.mint, mint);
    assert_eq!(info.owner, bob.pubkey());
    assert_eq!(info.amount, 100 * TOKEN - TOKEN / 2);
    assert_eq!(info.withheld_fee, TOKEN / 2);
    assert_eq!(info.state, AccountState::Initialized);
    assert_eq!(info.delegate, None);
    assert!(info.extensions.contains(&ExtensionType::TransferFeeAmount));
}

#[test]
fn raw_unpack_rejects_the_mint() {
    let (svm, _issuer, mint, _bob, _bob_account) = mint_and_paid_account();
    let data = svm.get_account(&mint).unwrap().data;

    assert!(Mint::unpack(&data).is_err());
    assert!(read_mint(&data).is_ok());
}

#[test]
fn raw_unpack_rejects_a_token_account() {
    let (svm, _issuer, _mint, _bob, bob_account) = mint_and_paid_account();
    let data = svm.get_account(&bob_account).unwrap().data;

    assert!(Account::unpack(&data).is_err());
    assert!(read_token_account(&data).is_ok());
}

#[test]
fn raw_unpack_of_the_base_bytes_misses_what_the_extensions_hold() {
    let (svm, _issuer, _mint, _bob, bob_account) = mint_and_paid_account();
    let data = svm.get_account(&bob_account).unwrap().data;

    let base = Account::unpack(&data[..Account::LEN]).unwrap();
    let info = read_token_account(&data).unwrap();

    // The base account knows the balance but has nowhere to keep the fee.
    assert_eq!(base.amount, info.amount);
    assert_eq!(info.withheld_fee, TOKEN / 2);
}

#[test]
fn a_token_account_is_not_read_as_a_mint() {
    let (svm, _issuer, _mint, _bob, bob_account) = mint_and_paid_account();
    let data = svm.get_account(&bob_account).unwrap().data;

    assert!(read_mint(&data).is_err());
}

#[test]
fn a_mint_is_not_read_as_a_token_account() {
    let (svm, _issuer, mint, _bob, _bob_account) = mint_and_paid_account();
    let data = svm.get_account(&mint).unwrap().data;

    assert!(read_token_account(&data).is_err());
}

#[test]
fn the_library_only_unpacks_state_through_state_with_extensions() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");

    for entry in fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        for (number, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            if line.trim_start().starts_with("//") || !line.contains("unpack") {
                continue;
            }
            assert!(
                name == "state.rs" && line.contains("StateWithExtensions::<"),
                "{name}:{} unpacks state another way: {}",
                number + 1,
                line.trim()
            );
        }
    }
}
