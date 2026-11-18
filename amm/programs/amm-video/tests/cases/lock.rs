use crate::*;

#[test]
fn authority_can_lock_and_unlock() {
    let (mut env, _lp) = Env::with_liquidity();
    let admin = env.admin.pubkey();

    env.send_as_admin(&[lock_ix(&env.pool, &admin)]).unwrap();
    assert!(env.config().locked);

    env.send_as_admin(&[unlock_ix(&env.pool, &admin)]).unwrap();
    assert!(!env.config().locked);

    // Trading works again after unlocking.
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    env.send(&[ix], &trader).unwrap();
}

#[test]
fn locked_pool_rejects_deposit_withdraw_and_swap() {
    let (mut env, lp) = Env::with_liquidity();
    let admin = env.admin.pubkey();
    env.send_as_admin(&[lock_ix(&env.pool, &admin)]).unwrap();

    let ix = deposit_ix(&env.pool, &lp.pubkey(), 10_000_000, LIQ_X, LIQ_Y);
    assert_error(env.send(&[ix], &lp), "PoolLocked");

    let ix = withdraw_ix(&env.pool, &lp.pubkey(), 10_000_000, 0, 0);
    assert_error(env.send(&[ix], &lp), "PoolLocked");

    let ix = swap_ix(&env.pool, &lp.pubkey(), true, 10_000_000, 0);
    assert_error(env.send(&[ix], &lp), "PoolLocked");
}

#[test]
fn other_wallets_cannot_lock() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = lock_ix(&env.pool, &lp.pubkey());
    assert_error(env.send(&[ix], &lp), "InvalidAuthority");
    assert!(!env.config().locked);
}

#[test]
fn other_wallets_cannot_unlock() {
    let (mut env, lp) = Env::with_liquidity();
    let admin = env.admin.pubkey();
    env.send_as_admin(&[lock_ix(&env.pool, &admin)]).unwrap();

    let ix = unlock_ix(&env.pool, &lp.pubkey());
    assert_error(env.send(&[ix], &lp), "InvalidAuthority");
    assert!(env.config().locked);
}

#[test]
fn pool_without_authority_cannot_be_locked() {
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, FEE, 0, None);
    env.send_as_admin(&[ix]).unwrap();

    let ix = lock_ix(&env.pool, &admin);
    assert_error(env.send_as_admin(&[ix]), "NoAuthoritySet");
}
