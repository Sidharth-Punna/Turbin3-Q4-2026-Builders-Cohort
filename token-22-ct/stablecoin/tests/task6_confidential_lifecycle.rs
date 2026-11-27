//! Task 6: the confidential lifecycle. Configure, approve, deposit, apply the
//! pending balance, transfer, apply again and withdraw.

mod common;

use {
    common::{token_error, Issuer, TOKEN},
    litesvm::LiteSVM,
    solana_instruction::{error::InstructionError, Instruction},
    solana_keypair::Keypair,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_transaction_error::TransactionError,
    solana_zk_sdk::encryption::elgamal::{ElGamalCiphertext, ElGamalKeypair},
    spl_token_2022_interface::{
        error::TokenError,
        extension::confidential_transfer::instruction::TransferWithFeeInstructionData,
        instruction::decode_instruction_data,
    },
    spl_token_confidential_transfer_proof_generation::errors::TokenProofGenerationError,
    stablecoin::{
        confidential::{
            self, ConfidentialBalance, ConfidentialError, ConfidentialKeys, TransferProofAccounts,
        },
        TOKEN_2022_PROGRAM_ID,
    },
};

/// 0.5% of the 100 tokens Alice sends Bob.
const FEE: u64 = TOKEN / 2;

/// The re-issued mint and two customers who have passed KYC. Alice holds
/// 1,000 public tokens. Neither account is configured for confidential
/// transfers yet.
struct World {
    svm: LiteSVM,
    payer: Keypair,
    issuer: Issuer,
    mint: Pubkey,
    alice: Keypair,
    alice_account: Pubkey,
    bob: Keypair,
    bob_account: Pubkey,
}

fn world() -> World {
    let (mut svm, payer) = common::setup();
    let issuer = Issuer::generate();
    let mint = common::create_confidential_mint(&mut svm, &payer, &issuer);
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
    World {
        svm,
        payer,
        issuer,
        mint,
        alice,
        alice_account,
        bob,
        bob_account,
    }
}

/// Both accounts are configured and approved, and Alice has 400 tokens in her
/// available confidential balance.
fn funded_world() -> (World, ConfidentialKeys, ConfidentialKeys) {
    let mut world = world();
    let alice_keys = world.configure_and_approve_alice();
    let bob_keys = world.configure_and_approve_bob();
    world.deposit(400 * TOKEN).unwrap();
    world.apply_alice(&alice_keys);
    (world, alice_keys, bob_keys)
}

/// The temporary accounts of one confidential transfer.
struct ProofKeys(Vec<Keypair>);

impl ProofKeys {
    fn generate() -> Self {
        Self((0..6).map(|_| Keypair::new()).collect())
    }

    fn accounts(&self) -> TransferProofAccounts {
        TransferProofAccounts {
            record: self.0[0].pubkey(),
            range: self.0[1].pubkey(),
            equality: self.0[2].pubkey(),
            ciphertext_validity: self.0[3].pubkey(),
            fee_sigma: self.0[4].pubkey(),
            fee_ciphertext_validity: self.0[5].pubkey(),
        }
    }
}

impl World {
    fn data(&self, address: &Pubkey) -> Vec<u8> {
        self.svm.get_account(address).unwrap().data
    }

    fn configure_and_approve_alice(&mut self) -> ConfidentialKeys {
        common::configure_and_approve(
            &mut self.svm,
            &self.payer,
            &self.issuer,
            &self.mint,
            &self.alice,
            &self.alice_account,
        )
    }

    fn configure_and_approve_bob(&mut self) -> ConfidentialKeys {
        common::configure_and_approve(
            &mut self.svm,
            &self.payer,
            &self.issuer,
            &self.mint,
            &self.bob,
            &self.bob_account,
        )
    }

    /// Bob configures his account. The issuer has not approved it.
    fn configure_bob(&mut self) -> ConfidentialKeys {
        let keys = ConfidentialKeys::derive(&self.bob, &self.bob_account).unwrap();
        let configure = confidential::configure_account(
            &self.payer.pubkey(),
            &self.bob.pubkey(),
            &self.mint,
            &self.bob_account,
            &keys,
        )
        .unwrap();
        common::send(&mut self.svm, &self.payer, &[&self.bob], &configure).unwrap();
        keys
    }

    /// The issuer's approval of Bob's account, signed by `authority`.
    fn approve_bob(&mut self, authority: &Keypair) -> Result<(), TransactionError> {
        let approve =
            confidential::approve_account(&self.mint, &self.bob_account, &authority.pubkey())
                .unwrap();
        common::send(&mut self.svm, &self.payer, &[authority], &[approve])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    /// Alice deposits `amount` of her public balance.
    fn deposit(&mut self, amount: u64) -> Result<(), TransactionError> {
        self.deposit_from(
            &self.alice.insecure_clone(),
            &self.alice_account.clone(),
            amount,
        )
    }

    fn deposit_from(
        &mut self,
        owner: &Keypair,
        account: &Pubkey,
        amount: u64,
    ) -> Result<(), TransactionError> {
        let deposit = confidential::deposit(
            &self.data(&self.mint),
            &owner.pubkey(),
            &self.mint,
            account,
            amount,
        )
        .unwrap();
        common::send(&mut self.svm, &self.payer, &[owner], &[deposit])
            .map(|_| ())
            .map_err(|failure| failure.err)
    }

    fn apply_alice(&mut self, keys: &ConfidentialKeys) {
        self.apply(
            &self.alice.insecure_clone(),
            &self.alice_account.clone(),
            keys,
        );
    }

    fn apply_bob(&mut self, keys: &ConfidentialKeys) {
        self.apply(&self.bob.insecure_clone(), &self.bob_account.clone(), keys);
    }

    fn apply(&mut self, owner: &Keypair, account: &Pubkey, keys: &ConfidentialKeys) {
        let apply = confidential::apply_pending_balance(
            &self.data(account),
            &owner.pubkey(),
            account,
            keys,
        )
        .unwrap();
        common::send(&mut self.svm, &self.payer, &[owner], &[apply]).unwrap();
    }

    /// The transactions of Alice's confidential transfer of `amount` to Bob.
    fn build_transfer(
        &self,
        amount: u64,
        keys: &ConfidentialKeys,
        proof_keys: &ProofKeys,
    ) -> Result<Vec<Vec<Instruction>>, ConfidentialError> {
        confidential::transfer(
            &self.data(&self.mint),
            &self.data(&self.alice_account),
            &self.data(&self.bob_account),
            common::epoch(&self.svm),
            &self.payer.pubkey(),
            &self.alice.pubkey(),
            &self.mint,
            &self.alice_account,
            &self.bob_account,
            amount,
            keys,
            &proof_keys.accounts(),
            &self.svm.get_sysvar::<Rent>(),
        )
    }

    fn send_transfer(
        &mut self,
        transactions: &[Vec<Instruction>],
        proof_keys: &ProofKeys,
    ) -> Result<(), TransactionError> {
        let mut keyring: Vec<&Keypair> = proof_keys.0.iter().collect();
        keyring.push(&self.alice);
        common::send_all(&mut self.svm, &self.payer, &keyring, transactions)
            .map_err(|failure| failure.err)
    }

    /// Alice sends Bob `amount` confidentially.
    fn transfer(&mut self, amount: u64, keys: &ConfidentialKeys) {
        let proof_keys = ProofKeys::generate();
        let transactions = self.build_transfer(amount, keys, &proof_keys).unwrap();
        self.send_transfer(&transactions, &proof_keys).unwrap();
    }

    /// The transactions of Bob's withdrawal of `amount`.
    fn build_withdraw(
        &self,
        amount: u64,
        keys: &ConfidentialKeys,
        range_context: &Keypair,
    ) -> Result<Vec<Vec<Instruction>>, ConfidentialError> {
        confidential::withdraw(
            &self.data(&self.mint),
            &self.data(&self.bob_account),
            &self.payer.pubkey(),
            &self.bob.pubkey(),
            &self.mint,
            &self.bob_account,
            amount,
            keys,
            &range_context.pubkey(),
            &self.svm.get_sysvar::<Rent>(),
        )
    }

    /// Bob withdraws `amount` to his public balance.
    fn withdraw(&mut self, amount: u64, keys: &ConfidentialKeys) {
        let range_context = Keypair::new();
        let transactions = self.build_withdraw(amount, keys, &range_context).unwrap();
        common::send_all(
            &mut self.svm,
            &self.payer,
            &[&self.bob, &range_context],
            &transactions,
        )
        .unwrap();
    }

    fn alice_balance(&self, keys: &ConfidentialKeys) -> ConfidentialBalance {
        common::confidential_balance(&self.svm, &self.alice_account, keys)
    }

    fn bob_balance(&self, keys: &ConfidentialKeys) -> ConfidentialBalance {
        common::confidential_balance(&self.svm, &self.bob_account, keys)
    }
}

/// Decrypts a ciphertext that holds a small amount.
fn decrypt(keypair: &ElGamalKeypair, ciphertext: impl TryInto<ElGamalCiphertext>) -> u64 {
    let ciphertext = ciphertext.try_into().ok().unwrap();
    keypair.secret().decrypt_u32(&ciphertext).unwrap()
}

#[test]
fn the_whole_lifecycle_runs_end_to_end() {
    let mut world = world();

    let alice_keys = world.configure_and_approve_alice();
    let bob_keys = world.configure_and_approve_bob();

    world.deposit(400 * TOKEN).unwrap();
    world.apply_alice(&alice_keys);
    world.transfer(100 * TOKEN, &alice_keys);
    world.apply_bob(&bob_keys);
    world.withdraw(60 * TOKEN, &bob_keys);

    assert_eq!(
        common::balance(&world.svm, &world.alice_account),
        600 * TOKEN
    );
    assert_eq!(
        world.alice_balance(&alice_keys),
        ConfidentialBalance {
            pending: 0,
            available: 300 * TOKEN
        }
    );
    assert_eq!(common::balance(&world.svm, &world.bob_account), 60 * TOKEN);
    assert_eq!(
        world.bob_balance(&bob_keys),
        ConfidentialBalance {
            pending: 0,
            available: 40 * TOKEN - FEE
        }
    );
}

#[test]
fn anyone_can_create_a_token_account_but_only_its_owner_can_configure_it() {
    // `world()` already had the payer create Bob's token account for him.
    let mut world = world();
    let bob_keys = ConfidentialKeys::derive(&world.bob, &world.bob_account).unwrap();
    let by_bob = confidential::configure_account(
        &world.payer.pubkey(),
        &world.bob.pubkey(),
        &world.mint,
        &world.bob_account,
        &bob_keys,
    )
    .unwrap();
    // Bob makes room on the account. A stranger then tries to put their own
    // encryption key on it.
    common::send(&mut world.svm, &world.payer, &[&world.bob], &by_bob[..1]).unwrap();
    let stranger = Keypair::new();
    let stranger_keys = ConfidentialKeys::derive(&stranger, &world.bob_account).unwrap();
    let by_stranger = confidential::configure_account(
        &world.payer.pubkey(),
        &stranger.pubkey(),
        &world.mint,
        &world.bob_account,
        &stranger_keys,
    )
    .unwrap();

    let failure = common::send(
        &mut world.svm,
        &world.payer,
        &[&stranger],
        &by_stranger[1..],
    )
    .unwrap_err();
    assert_eq!(failure.err, token_error(TokenError::OwnerMismatch));

    common::send(&mut world.svm, &world.payer, &[&world.bob], &by_bob[1..]).unwrap();
    let configured = common::token_account(&world.svm, &world.bob_account)
        .confidential
        .unwrap();
    assert_eq!(
        configured.elgamal_pubkey,
        (*bob_keys.elgamal.pubkey()).into()
    );
}

#[test]
fn a_configured_account_cannot_be_used_until_the_issuer_approves_it() {
    let mut world = world();
    world.configure_bob();
    let (bob, bob_account) = (world.bob.insecure_clone(), world.bob_account);
    common::mint_tokens(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &bob_account,
        10 * TOKEN,
    );
    let approved = |world: &World| {
        bool::from(
            common::token_account(&world.svm, &bob_account)
                .confidential
                .unwrap()
                .approved,
        )
    };

    assert!(!approved(&world));
    let error = world
        .deposit_from(&bob, &bob_account, 10 * TOKEN)
        .unwrap_err();
    assert_eq!(
        error,
        token_error(TokenError::ConfidentialTransferAccountNotApproved)
    );

    let authority = world
        .issuer
        .confidential_transfer_authority
        .insecure_clone();
    world.approve_bob(&authority).unwrap();

    assert!(approved(&world));
    world.deposit_from(&bob, &bob_account, 10 * TOKEN).unwrap();
}

#[test]
fn only_the_confidential_transfer_authority_can_approve_an_account() {
    let mut world = world();
    world.configure_bob();
    let freeze_authority = world.issuer.freeze_authority.insecure_clone();
    let bob = world.bob.insecure_clone();

    for not_the_authority in [freeze_authority, bob] {
        let error = world.approve_bob(&not_the_authority).unwrap_err();
        assert_eq!(
            error,
            TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)
        );
    }
    let bob_account = common::token_account(&world.svm, &world.bob_account);
    assert!(!bool::from(bob_account.confidential.unwrap().approved));
}

#[test]
fn kyc_and_confidential_approval_are_separate_gates() {
    let mut world = world();
    // Carol's account is new, so it is still frozen.
    let carol = Keypair::new();
    let carol_account =
        common::create_token_account(&mut world.svm, &world.payer, &world.mint, &carol.pubkey());

    // She can configure it and the issuer can approve it all the same.
    common::configure_and_approve(
        &mut world.svm,
        &world.payer,
        &world.issuer,
        &world.mint,
        &carol,
        &carol_account,
    );

    // The freeze is what keeps her out until she passes KYC.
    let error = world.deposit_from(&carol, &carol_account, 0).unwrap_err();
    assert_eq!(error, token_error(TokenError::AccountFrozen));
}

#[test]
fn a_transfer_to_an_account_the_issuer_has_not_approved_is_rejected() {
    let mut world = world();
    let alice_keys = world.configure_and_approve_alice();
    world.configure_bob();
    world.deposit(400 * TOKEN).unwrap();
    world.apply_alice(&alice_keys);
    let proof_keys = ProofKeys::generate();
    let transactions = world
        .build_transfer(100 * TOKEN, &alice_keys, &proof_keys)
        .unwrap();

    let error = world.send_transfer(&transactions, &proof_keys).unwrap_err();

    // Every proof verified. It is the transfer itself that is refused.
    assert_eq!(
        error,
        token_error(TokenError::ConfidentialTransferAccountNotApproved)
    );
}

#[test]
fn deposit_moves_public_tokens_into_the_pending_balance() {
    let mut world = world();
    let alice_keys = world.configure_and_approve_alice();

    world.deposit(400 * TOKEN).unwrap();

    assert_eq!(
        common::balance(&world.svm, &world.alice_account),
        600 * TOKEN
    );
    assert_eq!(
        world.alice_balance(&alice_keys),
        ConfidentialBalance {
            pending: 400 * TOKEN,
            available: 0
        }
    );
}

#[test]
fn a_pending_balance_cannot_be_sent_until_it_is_applied() {
    let mut world = world();
    let alice_keys = world.configure_and_approve_alice();
    world.configure_and_approve_bob();
    world.deposit(400 * TOKEN).unwrap();

    let result = world.build_transfer(100 * TOKEN, &alice_keys, &ProofKeys::generate());

    assert_eq!(
        result.unwrap_err(),
        ConfidentialError::Proof(TokenProofGenerationError::NotEnoughFunds)
    );
}

#[test]
fn apply_pending_balance_makes_a_deposit_spendable() {
    let mut world = world();
    let alice_keys = world.configure_and_approve_alice();
    world.deposit(400 * TOKEN).unwrap();

    world.apply_alice(&alice_keys);

    assert_eq!(
        world.alice_balance(&alice_keys),
        ConfidentialBalance {
            pending: 0,
            available: 400 * TOKEN
        }
    );
}

#[test]
fn transfer_moves_the_amount_less_the_fee_and_leaves_public_balances_alone() {
    let (mut world, alice_keys, bob_keys) = funded_world();

    world.transfer(100 * TOKEN, &alice_keys);

    assert_eq!(
        world.alice_balance(&alice_keys),
        ConfidentialBalance {
            pending: 0,
            available: 300 * TOKEN
        }
    );
    assert_eq!(
        world.bob_balance(&bob_keys),
        ConfidentialBalance {
            pending: 100 * TOKEN - FEE,
            available: 0
        }
    );
    assert_eq!(
        common::balance(&world.svm, &world.alice_account),
        600 * TOKEN
    );
    assert_eq!(common::balance(&world.svm, &world.bob_account), 0);
}

#[test]
fn transfer_amount_is_not_in_any_transaction_but_the_auditor_can_decrypt_it() {
    let (world, alice_keys, _bob_keys) = funded_world();
    let amount = 100 * TOKEN;

    let transactions = world
        .build_transfer(amount, &alice_keys, &ProofKeys::generate())
        .unwrap();

    let instructions: Vec<&Instruction> = transactions.iter().flatten().collect();
    let amount_bytes = amount.to_le_bytes();
    assert!(instructions.iter().all(|instruction| !instruction
        .data
        .windows(amount_bytes.len())
        .any(|window| window == amount_bytes)));

    // The transfer is the only Token-2022 instruction in the list.
    let transfer = instructions
        .iter()
        .find(|instruction| instruction.program_id == TOKEN_2022_PROGRAM_ID)
        .unwrap();
    let data: &TransferWithFeeInstructionData =
        decode_instruction_data(&transfer.data[1..]).unwrap();
    let auditor = &world.issuer.auditor;
    let lo = decrypt(auditor, data.transfer_amount_auditor_ciphertext_lo);
    let hi = decrypt(auditor, data.transfer_amount_auditor_ciphertext_hi);
    assert_eq!(lo + (hi << 16), amount);
}

#[test]
fn the_fee_on_a_confidential_transfer_is_withheld_encrypted_to_the_issuer() {
    let (mut world, alice_keys, _bob_keys) = funded_world();

    world.transfer(100 * TOKEN, &alice_keys);

    let bob_account = common::token_account(&world.svm, &world.bob_account);
    let withheld = decrypt(
        &world.issuer.withheld_fee_decryptor,
        bob_account.confidential_withheld_fee.unwrap(),
    );
    assert_eq!(withheld, FEE);
    // Nothing is withheld in the clear.
    assert_eq!(bob_account.withheld_fee, 0);
}

#[test]
fn the_temporary_proof_accounts_are_closed_after_the_transfer() {
    let (mut world, alice_keys, _bob_keys) = funded_world();
    let proof_keys = ProofKeys::generate();
    let transactions = world
        .build_transfer(100 * TOKEN, &alice_keys, &proof_keys)
        .unwrap();

    world.send_transfer(&transactions, &proof_keys).unwrap();

    for key in &proof_keys.0 {
        assert_eq!(world.svm.get_balance(&key.pubkey()).unwrap_or(0), 0);
    }
}

#[test]
fn a_received_balance_cannot_be_withdrawn_until_it_is_applied() {
    let (mut world, alice_keys, bob_keys) = funded_world();
    world.transfer(100 * TOKEN, &alice_keys);

    let before = world.build_withdraw(60 * TOKEN, &bob_keys, &Keypair::new());
    assert_eq!(
        before.unwrap_err(),
        ConfidentialError::Proof(TokenProofGenerationError::NotEnoughFunds)
    );

    world.apply_bob(&bob_keys);
    world.withdraw(60 * TOKEN, &bob_keys);
    assert_eq!(common::balance(&world.svm, &world.bob_account), 60 * TOKEN);
}

#[test]
fn withdraw_moves_tokens_back_to_the_public_balance() {
    let (mut world, alice_keys, bob_keys) = funded_world();
    world.transfer(100 * TOKEN, &alice_keys);
    world.apply_bob(&bob_keys);

    world.withdraw(60 * TOKEN, &bob_keys);

    assert_eq!(common::balance(&world.svm, &world.bob_account), 60 * TOKEN);
    assert_eq!(
        world.bob_balance(&bob_keys),
        ConfidentialBalance {
            pending: 0,
            available: 40 * TOKEN - FEE
        }
    );
}

#[test]
fn a_withdrawal_larger_than_the_available_balance_cannot_be_built() {
    let (mut world, alice_keys, bob_keys) = funded_world();
    world.transfer(100 * TOKEN, &alice_keys);
    world.apply_bob(&bob_keys);

    let result = world.build_withdraw(100 * TOKEN, &bob_keys, &Keypair::new());

    assert_eq!(
        result.unwrap_err(),
        ConfidentialError::Proof(TokenProofGenerationError::NotEnoughFunds)
    );
}
