//! Checks that the test validator has what the rest of the suite relies on.

mod common;

use {
    solana_clock::Clock,
    solana_zk_sdk::{
        encryption::elgamal::ElGamalKeypair,
        zk_elgamal_proof_program::{
            instruction::ProofInstruction, proof_data::PubkeyValidityProofData,
        },
    },
    stablecoin::TOKEN_2022_PROGRAM_ID,
};

#[test]
fn token_2022_is_deployed() {
    let (svm, _payer) = common::setup();

    let program = svm.get_account(&TOKEN_2022_PROGRAM_ID).unwrap();

    assert!(program.executable);
}

#[test]
fn associated_token_account_program_is_deployed() {
    let (svm, _payer) = common::setup();

    let program = svm
        .get_account(&spl_associated_token_account_interface::program::ID)
        .unwrap();

    assert!(program.executable);
}

#[test]
fn zk_elgamal_proof_program_accepts_a_valid_proof() {
    let (mut svm, payer) = common::setup();
    let keypair = ElGamalKeypair::new_rand();
    let proof = PubkeyValidityProofData::new(&keypair).unwrap();

    let verify = ProofInstruction::VerifyPubkeyValidity.encode_verify_proof(None, &proof);

    common::send(&mut svm, &payer, &[], &[verify]).unwrap();
}

#[test]
fn zk_elgamal_proof_program_rejects_a_proof_for_another_key() {
    let (mut svm, payer) = common::setup();
    let keypair = ElGamalKeypair::new_rand();
    let other = ElGamalKeypair::new_rand();
    let mut proof = PubkeyValidityProofData::new(&keypair).unwrap();
    proof.context = PubkeyValidityProofData::new(&other).unwrap().context;

    let verify = ProofInstruction::VerifyPubkeyValidity.encode_verify_proof(None, &proof);

    common::send(&mut svm, &payer, &[], &[verify]).unwrap_err();
}

#[test]
fn clock_moves_to_a_later_epoch() {
    let (mut svm, _payer) = common::setup();

    common::set_epoch(&mut svm, 7);

    assert_eq!(svm.get_sysvar::<Clock>().epoch, 7);
}
