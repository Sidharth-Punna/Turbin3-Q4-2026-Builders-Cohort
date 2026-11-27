//! The confidential transfer lifecycle on the re-issued mint: configure,
//! approve, deposit, apply the pending balance, transfer and withdraw.
//!
//! A confidential balance has two parts. Deposits and incoming transfers land
//! in the pending balance. Only the available balance can be spent, and the
//! owner moves pending into available with `ApplyPendingBalance`.

use {
    crate::{
        state::{read_mint, read_token_account},
        TOKEN_2022_PROGRAM_ID,
    },
    bytemuck::Pod,
    solana_compute_budget_interface::ComputeBudgetInstruction,
    solana_instruction::Instruction,
    solana_program_error::ProgramError,
    solana_pubkey::Pubkey,
    solana_rent::Rent,
    solana_signer::Signer,
    solana_system_interface::instruction::create_account,
    solana_zk_sdk::{
        encryption::{
            auth_encryption::{AeCiphertext, AeKey},
            elgamal::{ElGamalCiphertext, ElGamalKeypair, ElGamalPubkey},
        },
        zk_elgamal_proof_program::{
            self,
            instruction::{close_context_state, ContextStateInfo, ProofInstruction},
            proof_data::{
                BatchedRangeProofContext, BatchedRangeProofU256Data, PubkeyValidityProofData,
                ZkProofData,
            },
            state::ProofContextState,
        },
    },
    spl_record::state::RecordData,
    spl_token_2022_interface::{
        extension::{
            confidential_transfer::{
                self, ConfidentialTransferAccount, DEFAULT_MAXIMUM_PENDING_BALANCE_CREDIT_COUNTER,
                PENDING_BALANCE_LO_BIT_LENGTH,
            },
            ExtensionType,
        },
        instruction::reallocate,
    },
    spl_token_confidential_transfer_proof_extraction::instruction::ProofLocation,
    spl_token_confidential_transfer_proof_generation::{
        errors::TokenProofGenerationError, transfer_with_fee::transfer_with_fee_split_proof_data,
        withdraw::withdraw_proof_data,
    },
    std::{mem::size_of, num::NonZeroI8},
};

/// Verifying the 256-bit range proof costs about 368,000 compute units, more
/// than a transaction gets by default.
const RANGE_PROOF_U256_COMPUTE_UNITS: u32 = 400_000;

/// Proof bytes written to the record account in the transaction that also
/// creates it. The rest goes in a second transaction.
const FIRST_RECORD_CHUNK_LEN: usize = 800;

/// A proof that sits in the instruction right after the one that needs it.
const NEXT_INSTRUCTION: NonZeroI8 = NonZeroI8::new(1).unwrap();

/// Why a confidential operation couldn't be built.
#[derive(Debug, PartialEq)]
pub enum ConfidentialError {
    /// An account couldn't be read or an instruction couldn't be built.
    Program(ProgramError),
    /// A proof couldn't be generated. `NotEnoughFunds` means the available
    /// balance doesn't cover the amount.
    Proof(TokenProofGenerationError),
    /// The keys couldn't be derived from the owner's signature.
    KeyDerivation,
    /// The keys don't decrypt this account's balance.
    Decryption,
    /// The account hasn't been configured for confidential transfers.
    NotConfigured,
    /// The mint has no confidential transfers.
    NotAConfidentialMint,
}

impl From<ProgramError> for ConfidentialError {
    fn from(error: ProgramError) -> Self {
        Self::Program(error)
    }
}

impl From<TokenProofGenerationError> for ConfidentialError {
    fn from(error: TokenProofGenerationError) -> Self {
        Self::Proof(error)
    }
}

/// The owner's two keys for one token account.
///
/// The ElGamal key encrypts the balances the chain does arithmetic on. The
/// AES key encrypts a copy of the available balance that the owner can read
/// back quickly.
pub struct ConfidentialKeys {
    pub elgamal: ElGamalKeypair,
    pub aes: AeKey,
}

impl ConfidentialKeys {
    /// Derives both keys from the owner's signature over the token account
    /// address, so the wallet is the only secret the owner has to keep.
    pub fn derive(owner: &dyn Signer, token_account: &Pubkey) -> Result<Self, ConfidentialError> {
        let seed = token_account.to_bytes();
        Ok(Self {
            elgamal: ElGamalKeypair::new_from_signer(owner, &seed)
                .map_err(|_| ConfidentialError::KeyDerivation)?,
            aes: AeKey::new_from_signer(owner, &seed)
                .map_err(|_| ConfidentialError::KeyDerivation)?,
        })
    }
}

/// A confidential balance, decrypted by its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfidentialBalance {
    /// Received but not spendable yet.
    pub pending: u64,
    /// Spendable.
    pub available: u64,
}

/// Decrypts the confidential balance of a token account.
pub fn balance(
    account_data: &[u8],
    keys: &ConfidentialKeys,
) -> Result<ConfidentialBalance, ConfidentialError> {
    decrypt_balance(&confidential_state(account_data)?, keys)
}

fn confidential_state(
    account_data: &[u8],
) -> Result<ConfidentialTransferAccount, ConfidentialError> {
    read_token_account(account_data)?
        .confidential
        .ok_or(ConfidentialError::NotConfigured)
}

fn decrypt_balance(
    state: &ConfidentialTransferAccount,
    keys: &ConfidentialKeys,
) -> Result<ConfidentialBalance, ConfidentialError> {
    let decrypt_pending = |ciphertext| {
        let ciphertext =
            ElGamalCiphertext::try_from(ciphertext).map_err(|_| ConfidentialError::Decryption)?;
        keys.elgamal
            .secret()
            .decrypt_u32(&ciphertext)
            .ok_or(ConfidentialError::Decryption)
    };
    // The chain keeps the pending balance in two parts: the low 16 bits of
    // every credit added up, and the same for the bits above them.
    let pending = decrypt_pending(state.pending_balance_hi)?
        .checked_mul(1 << PENDING_BALANCE_LO_BIT_LENGTH)
        .and_then(|hi| hi.checked_add(decrypt_pending(state.pending_balance_lo).ok()?))
        .ok_or(ConfidentialError::Decryption)?;

    let available = AeCiphertext::try_from(state.decryptable_available_balance)
        .ok()
        .and_then(|ciphertext| keys.aes.decrypt(&ciphertext))
        .ok_or(ConfidentialError::Decryption)?;

    Ok(ConfidentialBalance { pending, available })
}

/// Instructions that set a token account up for confidential transfers. They
/// run in one transaction signed by `payer` and `owner`.
///
/// Anyone can create someone's associated token account, but only the owner
/// can do this: the account is about to hold an encryption key, and it has to
/// be the owner's. The instructions grow the account, store the ElGamal
/// public key and prove that the owner knows the matching secret key.
pub fn configure_account(
    payer: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_account: &Pubkey,
    keys: &ConfidentialKeys,
) -> Result<Vec<Instruction>, ConfidentialError> {
    let proof = PubkeyValidityProofData::new(&keys.elgamal)
        .map_err(TokenProofGenerationError::ProofGeneration)?;

    let mut instructions = vec![reallocate(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        payer,
        owner,
        &[],
        &[
            ExtensionType::ConfidentialTransferAccount,
            ExtensionType::ConfidentialTransferFeeAmount,
        ],
    )?];
    instructions.extend(confidential_transfer::instruction::configure_account(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        mint,
        &keys.aes.encrypt(0).into(),
        DEFAULT_MAXIMUM_PENDING_BALANCE_CREDIT_COUNTER,
        owner,
        &[],
        ProofLocation::InstructionOffset(NEXT_INSTRUCTION, &proof),
    )?);
    Ok(instructions)
}

/// The issuer's approval of a configured account, signed by the mint's
/// confidential transfer authority. Under the manual policy the account can't
/// deposit, send or receive confidentially until this lands.
pub fn approve_account(
    mint: &Pubkey,
    token_account: &Pubkey,
    authority: &Pubkey,
) -> Result<Instruction, ConfidentialError> {
    Ok(confidential_transfer::instruction::approve_account(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        mint,
        authority,
        &[],
    )?)
}

/// Moves `amount` from the public balance into the pending confidential
/// balance. Signed by `owner`. The amount of a deposit is public.
pub fn deposit(
    mint_data: &[u8],
    owner: &Pubkey,
    mint: &Pubkey,
    token_account: &Pubkey,
    amount: u64,
) -> Result<Instruction, ConfidentialError> {
    Ok(confidential_transfer::instruction::deposit(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        mint,
        amount,
        read_mint(mint_data)?.decimals,
        owner,
        &[],
    )?)
}

/// Moves everything pending into the available balance. Signed by `owner`.
pub fn apply_pending_balance(
    account_data: &[u8],
    owner: &Pubkey,
    token_account: &Pubkey,
    keys: &ConfidentialKeys,
) -> Result<Instruction, ConfidentialError> {
    let state = confidential_state(account_data)?;
    let balance = decrypt_balance(&state, keys)?;
    let new_available = balance
        .available
        .checked_add(balance.pending)
        .ok_or(ProgramError::ArithmeticOverflow)?;

    Ok(confidential_transfer::instruction::apply_pending_balance(
        &TOKEN_2022_PROGRAM_ID,
        token_account,
        state.pending_balance_credit_counter.into(),
        &keys.aes.encrypt(new_available).into(),
        owner,
        &[],
    )?)
}

/// Addresses of the temporary accounts a confidential transfer verifies its
/// proofs into. The caller generates a keypair for each one, because each
/// signs the transaction that creates it.
pub struct TransferProofAccounts {
    /// Holds the range proof, which is too large for a transaction.
    pub record: Pubkey,
    pub range: Pubkey,
    pub equality: Pubkey,
    pub ciphertext_validity: Pubkey,
    pub fee_sigma: Pubkey,
    pub fee_ciphertext_validity: Pubkey,
}

/// A confidential transfer of `amount` from `source` to `destination`, as the
/// list of transactions to send in order.
///
/// `payer` signs every transaction and gets the rent of the temporary
/// accounts back in the last one. Each temporary account signs the
/// transaction that creates it. `owner` signs only the transfer itself.
///
/// The mint charges a transfer fee, so this is a `TransferWithFee` with five
/// proofs. They show that the sender has the funds, that the amount and the
/// fee are encrypted correctly for the recipient, the auditor and the fee
/// collector, and that the fee is the right share of the amount. The fee is
/// the one the mint charges in `current_epoch`.
#[allow(clippy::too_many_arguments)]
pub fn transfer(
    mint_data: &[u8],
    source_data: &[u8],
    destination_data: &[u8],
    current_epoch: u64,
    payer: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    source: &Pubkey,
    destination: &Pubkey,
    amount: u64,
    keys: &ConfidentialKeys,
    proof_accounts: &TransferProofAccounts,
    rent: &Rent,
) -> Result<Vec<Vec<Instruction>>, ConfidentialError> {
    let mint_info = read_mint(mint_data)?;
    let confidential_mint = mint_info
        .confidential
        .as_ref()
        .ok_or(ConfidentialError::NotAConfidentialMint)?;
    let source_state = confidential_state(source_data)?;
    let destination_state = confidential_state(destination_data)?;
    let fee = mint_info.transfer_fee.get_epoch_fee(current_epoch);

    let elgamal_pubkey = |pod| {
        ElGamalPubkey::try_from(pod)
            .map_err(|_| ConfidentialError::Program(ProgramError::InvalidAccountData))
    };
    let auditor = confidential_mint
        .auditor_elgamal_pubkey
        .map(elgamal_pubkey)
        .transpose()?;
    let current_decryptable_balance =
        AeCiphertext::try_from(source_state.decryptable_available_balance)
            .map_err(|_| ConfidentialError::Decryption)?;
    let current_balance = keys
        .aes
        .decrypt(&current_decryptable_balance)
        .ok_or(ConfidentialError::Decryption)?;

    let proofs = transfer_with_fee_split_proof_data(
        &ElGamalCiphertext::try_from(source_state.available_balance)
            .map_err(|_| ConfidentialError::Decryption)?,
        &current_decryptable_balance,
        amount,
        &keys.elgamal,
        &keys.aes,
        &elgamal_pubkey(destination_state.elgamal_pubkey)?,
        auditor.as_ref(),
        &elgamal_pubkey(confidential_mint.withdraw_withheld_authority_elgamal_pubkey)?,
        fee.transfer_fee_basis_points.into(),
        fee.maximum_fee.into(),
    )?;
    let new_balance = current_balance
        .checked_sub(amount)
        .ok_or(TokenProofGenerationError::NotEnoughFunds)?;

    // Stage the range proof in a record account.
    let range_proof = bytemuck::bytes_of(&proofs.range_proof_data);
    let record_len = RecordData::WRITABLE_START_INDEX + range_proof.len();
    let (first_chunk, second_chunk) = range_proof.split_at(FIRST_RECORD_CHUNK_LEN);
    let mut transactions = vec![
        vec![
            create_account(
                payer,
                &proof_accounts.record,
                rent.minimum_balance(record_len),
                record_len as u64,
                &spl_record::id(),
            ),
            spl_record::instruction::initialize(&proof_accounts.record, payer),
            spl_record::instruction::write(&proof_accounts.record, payer, 0, first_chunk),
        ],
        vec![spl_record::instruction::write(
            &proof_accounts.record,
            payer,
            FIRST_RECORD_CHUNK_LEN as u64,
            second_chunk,
        )],
    ];

    // Verify each proof into its own context state account.
    transactions.push(vec![
        ComputeBudgetInstruction::set_compute_unit_limit(RANGE_PROOF_U256_COMPUTE_UNITS),
        create_context_state::<BatchedRangeProofContext>(payer, &proof_accounts.range, rent),
        ProofInstruction::VerifyBatchedRangeProofU256.encode_verify_proof_from_account(
            Some(ContextStateInfo {
                context_state_account: &proof_accounts.range,
                context_state_authority: payer,
            }),
            &proof_accounts.record,
            RecordData::WRITABLE_START_INDEX as u32,
        ),
    ]);
    transactions.push(verify_into_context_state(
        ProofInstruction::VerifyCiphertextCommitmentEquality,
        &proofs.equality_proof_data,
        payer,
        &proof_accounts.equality,
        rent,
    ));
    transactions.push(verify_into_context_state(
        ProofInstruction::VerifyBatchedGroupedCiphertext3HandlesValidity,
        &proofs
            .transfer_amount_ciphertext_validity_proof_data_with_ciphertext
            .proof_data,
        payer,
        &proof_accounts.ciphertext_validity,
        rent,
    ));
    transactions.push(verify_into_context_state(
        ProofInstruction::VerifyPercentageWithCap,
        &proofs.percentage_with_cap_proof_data,
        payer,
        &proof_accounts.fee_sigma,
        rent,
    ));
    transactions.push(verify_into_context_state(
        ProofInstruction::VerifyBatchedGroupedCiphertext2HandlesValidity,
        &proofs.fee_ciphertext_validity_proof_data,
        payer,
        &proof_accounts.fee_ciphertext_validity,
        rent,
    ));

    // The transfer, pointing at the five verified proofs.
    transactions.push(confidential_transfer::instruction::transfer_with_fee(
        &TOKEN_2022_PROGRAM_ID,
        source,
        mint,
        destination,
        &keys.aes.encrypt(new_balance).into(),
        &proofs
            .transfer_amount_ciphertext_validity_proof_data_with_ciphertext
            .ciphertext_lo,
        &proofs
            .transfer_amount_ciphertext_validity_proof_data_with_ciphertext
            .ciphertext_hi,
        owner,
        &[],
        ProofLocation::ContextStateAccount(&proof_accounts.equality),
        ProofLocation::ContextStateAccount(&proof_accounts.ciphertext_validity),
        ProofLocation::ContextStateAccount(&proof_accounts.fee_sigma),
        ProofLocation::ContextStateAccount(&proof_accounts.fee_ciphertext_validity),
        ProofLocation::ContextStateAccount(&proof_accounts.range),
    )?);

    // Close the temporary accounts and return their rent.
    let mut close: Vec<Instruction> = [
        &proof_accounts.range,
        &proof_accounts.equality,
        &proof_accounts.ciphertext_validity,
        &proof_accounts.fee_sigma,
        &proof_accounts.fee_ciphertext_validity,
    ]
    .into_iter()
    .map(|context_state| close_context(context_state, payer))
    .collect();
    close.push(spl_record::instruction::close_account(
        &proof_accounts.record,
        payer,
        payer,
    ));
    transactions.push(close);

    Ok(transactions)
}

/// Moves `amount` from the available confidential balance back to the public
/// balance, as the list of transactions to send in order.
///
/// `payer` signs every transaction, `range_context` signs the first and
/// `owner` signs the withdrawal. Only the available balance can be withdrawn,
/// so anything still pending has to be applied first. The amount of a
/// withdrawal is public.
#[allow(clippy::too_many_arguments)]
pub fn withdraw(
    mint_data: &[u8],
    account_data: &[u8],
    payer: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_account: &Pubkey,
    amount: u64,
    keys: &ConfidentialKeys,
    range_context: &Pubkey,
    rent: &Rent,
) -> Result<Vec<Vec<Instruction>>, ConfidentialError> {
    let state = confidential_state(account_data)?;
    let available = decrypt_balance(&state, keys)?.available;

    let proofs = withdraw_proof_data(
        &ElGamalCiphertext::try_from(state.available_balance)
            .map_err(|_| ConfidentialError::Decryption)?,
        available,
        amount,
        &keys.elgamal,
    )?;
    let remaining = available
        .checked_sub(amount)
        .ok_or(TokenProofGenerationError::NotEnoughFunds)?;

    Ok(vec![
        // The range proof and the account it is verified into don't fit in
        // one transaction together.
        vec![create_context_state::<BatchedRangeProofContext>(
            payer,
            range_context,
            rent,
        )],
        vec![
            ProofInstruction::VerifyBatchedRangeProofU64.encode_verify_proof(
                Some(ContextStateInfo {
                    context_state_account: range_context,
                    context_state_authority: payer,
                }),
                &proofs.range_proof_data,
            ),
        ],
        confidential_transfer::instruction::withdraw(
            &TOKEN_2022_PROGRAM_ID,
            token_account,
            mint,
            amount,
            read_mint(mint_data)?.decimals,
            &keys.aes.encrypt(remaining).into(),
            owner,
            &[],
            ProofLocation::InstructionOffset(NEXT_INSTRUCTION, &proofs.equality_proof_data),
            ProofLocation::ContextStateAccount(range_context),
        )?,
        vec![close_context(range_context, payer)],
    ])
}

/// Creates the account a proof of context type `U` is verified into.
fn create_context_state<U: Pod>(
    payer: &Pubkey,
    context_state: &Pubkey,
    rent: &Rent,
) -> Instruction {
    let space = size_of::<ProofContextState<U>>();
    create_account(
        payer,
        context_state,
        rent.minimum_balance(space),
        space as u64,
        &zk_elgamal_proof_program::id(),
    )
}

/// One transaction that creates a context state account and verifies `proof`
/// into it.
fn verify_into_context_state<T, U>(
    verify: ProofInstruction,
    proof: &T,
    payer: &Pubkey,
    context_state: &Pubkey,
    rent: &Rent,
) -> Vec<Instruction>
where
    T: Pod + ZkProofData<U>,
    U: Pod,
{
    vec![
        create_context_state::<U>(payer, context_state, rent),
        verify.encode_verify_proof(
            Some(ContextStateInfo {
                context_state_account: context_state,
                context_state_authority: payer,
            }),
            proof,
        ),
    ]
}

fn close_context(context_state: &Pubkey, payer: &Pubkey) -> Instruction {
    close_context_state(
        ContextStateInfo {
            context_state_account: context_state,
            context_state_authority: payer,
        },
        payer,
    )
}

// The range proof is split in two for the record account, so it has to be
// longer than the first chunk.
const _: () = assert!(size_of::<BatchedRangeProofU256Data>() > FIRST_RECORD_CHUNK_LEN);
