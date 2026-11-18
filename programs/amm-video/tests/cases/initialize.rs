use {
    crate::*,
    amm_video::constants::{CONFIG_SEED, LP_SEED, TREASURY_SEED},
};

#[test]
fn creates_config_lp_mint_vaults_and_treasury() {
    let env = Env::with_pool();
    let pool = &env.pool;

    let config = env.config();
    assert_eq!(config.seed, SEED);
    assert_eq!(config.authority, Some(env.admin.pubkey()));
    assert_eq!(config.mint_x, pool.mint_x);
    assert_eq!(config.mint_y, pool.mint_y);
    assert_eq!(config.fee, FEE);
    assert_eq!(config.protocol_fee, PROTOCOL_FEE);
    assert!(!config.locked);

    let program_id = amm_video::id();
    let bump = |seeds: &[&[u8]]| Pubkey::find_program_address(seeds, &program_id).1;
    assert_eq!(
        config.config_bump,
        bump(&[CONFIG_SEED, &SEED.to_le_bytes()])
    );
    assert_eq!(config.lp_bump, bump(&[LP_SEED, pool.config.as_ref()]));
    assert_eq!(
        config.treasury_bump,
        bump(&[TREASURY_SEED, pool.config.as_ref()])
    );

    let lp_mint = env.mint(&pool.mint_lp);
    assert_eq!(lp_mint.decimals, 6);
    assert_eq!(lp_mint.supply, 0);
    assert_eq!(lp_mint.mint_authority.unwrap(), pool.config);

    // Vaults are owned by the config PDA, treasury accounts by the treasury PDA.
    for (address, mint, owner) in [
        (pool.vault_x, pool.mint_x, pool.config),
        (pool.vault_y, pool.mint_y, pool.config),
        (pool.treasury_x, pool.mint_x, pool.treasury),
        (pool.treasury_y, pool.mint_y, pool.treasury),
    ] {
        let account = env
            .token_account(&address)
            .expect("token account should exist");
        assert_eq!(account.mint, mint);
        assert_eq!(account.owner, owner);
        assert_eq!(account.amount, 0);
    }
}

#[test]
fn rejects_total_fee_of_100_percent() {
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, 9_990, 10, Some(admin));
    assert_error(env.send_as_admin(&[ix]), "InvalidFee");
}

#[test]
fn rejects_protocol_fee_without_authority() {
    // Nobody could ever collect the treasury fees.
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, FEE, PROTOCOL_FEE, None);
    assert_error(env.send_as_admin(&[ix]), "NoAuthoritySet");
}

#[test]
fn allows_pool_without_authority_when_protocol_fee_is_zero() {
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, FEE, 0, None);
    env.send_as_admin(&[ix]).unwrap();
    assert_eq!(env.config().authority, None);
}

#[test]
fn rejects_same_mint_for_x_and_y() {
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let pool = Pool::new(SEED, env.pool.mint_x, env.pool.mint_x);
    let ix = initialize_ix(&pool, &admin, FEE, PROTOCOL_FEE, Some(admin));
    assert_error(env.send_as_admin(&[ix]), "IdenticalMints");
}

#[test]
fn rejects_reusing_a_seed() {
    let mut env = Env::with_pool();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, FEE, PROTOCOL_FEE, Some(admin));
    assert!(env.send_as_admin(&[ix]).is_err());
}

#[test]
fn different_seeds_create_separate_pools() {
    let mut env = Env::with_pool();
    let admin = env.admin.pubkey();
    let second = Pool::new(SEED + 1, env.pool.mint_x, env.pool.mint_y);
    let ix = initialize_ix(&second, &admin, 100, 0, Some(admin));
    env.send_as_admin(&[ix]).unwrap();

    assert_ne!(second.config, env.pool.config);
    assert_ne!(second.vault_x, env.pool.vault_x);
    assert_eq!(env.config().fee, FEE, "first pool is unchanged");
}
